//! Gemini Live: one connection that stays open, so the model remembers the screen and answers sooner.
//!
//! Its models answer only in sound or by calling a function. OpenDive gives them one function that takes
//! the usual reply. The result of the steps goes back as the answer to that call.
//! Protocol: https://ai.google.dev/api/live

use crate::byok::RequestOptions;
use crate::types::{TurnDelta, TurnRequest};
use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use opendive_core::{ByokConfig, ReasoningEffort};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::{net::TcpStream, sync::mpsc, time::timeout};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::{Message, client::IntoClientRequest}};

const PATH: &str = "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
/// Google ends a connection after about ten minutes. A new one is opened between two requests before that.
const MAX_AGE: Duration = Duration::from_secs(8 * 60);
const MAX_TURNS: usize = 20;
const SILENCE: Duration = Duration::from_secs(45);
const NEXT_TASK: &str = "[NEXT MESSAGE]: The steps above are over, their element ids no longer count. Do only what follows.\n";
const HOW_TO_REPLY: &str = "\nAlways reply by calling the function `reply` once. Its `json` argument is the whole JSON object described above. Never speak instead.";

pub fn is_live_model(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m.starts_with("gemini") && m.contains("live") && !["translate", "transcribe", "duplex"].iter().any(|other| m.contains(other))
}

pub struct LiveSession {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    model: String,
    system_prompt: String,
    /// The call that waits for the result of its steps.
    waiting: Option<String>,
    opened: Instant,
    turns: usize,
    closing: bool,
}

impl LiveSession {
    pub fn fits(&self, req: &TurnRequest) -> bool {
        self.model == req.model && self.system_prompt == req.system_prompt && !self.closing && self.turns < MAX_TURNS && self.opened.elapsed() < MAX_AGE
    }

    pub async fn open(byok: &ByokConfig, model: &str, effort: ReasoningEffort, system_prompt: &str) -> Result<Self> {
        let key = byok.gemini_api_key.trim();
        if key.is_empty() { bail!("Gemini API key is empty — set it in Settings"); }
        let base = match byok.gemini_base_url.trim().trim_end_matches('/') {
            "" => "https://generativelanguage.googleapis.com",
            own => own,
        };
        let address = format!("{}{PATH}", base.replacen("http", "ws", 1));
        let mut request = address.into_client_request().context("The address of the Gemini API is not valid")?;
        request.headers_mut().extend(RequestOptions::parse(byok)?.headers());
        // In a header, because errors can include the address.
        let mut key = tokio_tungstenite::tungstenite::http::HeaderValue::from_str(key).map_err(|_| anyhow!("The Gemini API key holds characters that a key can't have"))?;
        key.set_sensitive(true);
        request.headers_mut().insert("x-goog-api-key", key);
        let (socket, _) = timeout(Duration::from_secs(10), connect_async(request)).await.context("Gemini Live did not answer in 10 seconds")?
            .context("Gemini Live refused the connection")?;
        let mut session = Self {
            socket, model: model.into(), system_prompt: system_prompt.into(), waiting: None, opened: Instant::now(), turns: 0, closing: false,
        };
        let mut setup = json!({ "setup": {
            "model": format!("models/{}", model.trim().trim_start_matches("models/")),
            "generationConfig": { "responseModalities": ["AUDIO"] },
            "systemInstruction": { "parts": [{ "text": format!("{system_prompt}{HOW_TO_REPLY}") }] },
            "tools": [{ "functionDeclarations": [{
                "name": "reply",
                "description": "Carries out the steps on the user's computer, or says that the task is done. Answers with the result and the new screen.",
                "parameters": { "type": "OBJECT", "properties": { "json": { "type": "STRING", "description": "The complete JSON reply" } }, "required": ["json"] }
            }] }],
            "outputAudioTranscription": {},
            // Without it, a session with pictures ends after two minutes.
            "contextWindowCompression": { "slidingWindow": {} }
        }});
        if model.contains("extended-thinking") {
            let level = match effort { ReasoningEffort::None | ReasoningEffort::Low => "low", ReasoningEffort::Medium => "medium", _ => "high" };
            setup["setup"]["generationConfig"]["thinkingConfig"] = json!({ "thinkingLevel": level });
        }
        session.send(setup).await?;
        loop {
            let message = timeout(Duration::from_secs(15), session.read()).await.context("Gemini Live did not get ready")??;
            if message.get("setupComplete").is_some() { return Ok(session); }
        }
    }

    async fn send(&mut self, message: Value) -> Result<()> {
        self.socket.send(Message::text(message.to_string())).await.context("The connection to Gemini Live broke")
    }

    async fn read(&mut self) -> Result<Value> {
        loop {
            match self.socket.next().await {
                Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).context("Gemini Live sent something unreadable"),
                // Google sends its JSON in binary frames.
                Some(Ok(Message::Binary(bytes))) => return serde_json::from_slice(&bytes).context("Gemini Live sent something unreadable"),
                Some(Ok(Message::Close(why))) => bail!("Gemini Live ended the connection{}", why.map(|w| format!(": {}", w.reason)).unwrap_or_default()),
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(e).context("The connection to Gemini Live broke"),
                None => bail!("Gemini Live ended the connection"),
            }
        }
    }

    /// Sends a request and waits for the reply, in the same form other models give it.
    pub async fn ask(&mut self, req: &TurnRequest, deltas: Option<&mpsc::UnboundedSender<TurnDelta>>) -> Result<String> {
        for image in &req.images {
            self.send(json!({ "realtimeInput": { "video": { "mimeType": image.mime_type, "data": image.base64_data } } })).await?;
        }
        let next_task = if req.new_session && self.turns > 0 { NEXT_TASK } else { "" };
        let prompt = format!("{next_task}{}", req.prompt);
        self.turns += 1;
        match self.waiting.take() {
            Some(id) => self.send(json!({ "toolResponse": { "functionResponses": [{ "id": id, "name": "reply", "response": { "result": prompt } }] } })).await?,
            None => self.send(json!({ "realtimeInput": { "text": prompt } })).await?,
        }
        let mut spoken = String::new();
        loop {
            let message = timeout(SILENCE, self.read()).await.context("Gemini Live did not answer in time")??;
            self.closing |= message.get("goAway").is_some();
            if let Some(call) = message["toolCall"]["functionCalls"].as_array().and_then(|calls| calls.iter().find(|c| c["name"] == "reply")) {
                self.waiting = call["id"].as_str().map(String::from);
                let reply = match &call["args"]["json"] {
                    Value::String(json) => json.clone(),
                    Value::Null => call["args"].to_string(),
                    object => object.to_string(),
                };
                if let Some(tx) = deltas { let _ = tx.send(TurnDelta::Text(reply.clone())); }
                return Ok(reply);
            }
            let content = &message["serverContent"];
            if content["interrupted"] == true { spoken.clear(); }
            if let Some(words) = content["outputTranscription"]["text"].as_str() { spoken.push_str(words); }
            if content["turnComplete"] == true && !spoken.trim().is_empty() {
                // It spoke after all. Its words are the answer.
                let reply = json!({ "done": spoken.trim() }).to_string();
                if let Some(tx) = deltas { let _ = tx.send(TurnDelta::Text(reply.clone())); }
                return Ok(reply);
            }
        }
    }
}

/// Goes on with `last` if it still fits, otherwise opens a connection. Hands the open one back.
pub async fn ask(last: Option<LiveSession>, byok: &ByokConfig, req: &TurnRequest, deltas: Option<&mpsc::UnboundedSender<TurnDelta>>) -> Result<(LiveSession, String)> {
    if let Some(mut session) = last.filter(|s| s.fits(req)) {
        match session.ask(req, deltas).await {
            Ok(reply) => return Ok((session, reply)),
            Err(e) => tracing::info!("Opening a new Gemini Live connection: {e:#}"),
        }
    }
    let mut session = LiveSession::open(byok, &req.model, req.effort, &req.system_prompt).await?;
    let reply = session.ask(req, deltas).await?;
    Ok((session, reply))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn request(prompt: &str, new_session: bool) -> TurnRequest {
        TurnRequest {
            system_prompt: "SYS".into(), prompt: prompt.into(), images: vec![crate::types::ChatImage { mime_type: "image/jpeg".into(), base64_data: "AAAA".into() }],
            model: "gemini-4-live".into(), effort: ReasoningEffort::Low, codex_fast: false, new_session,
        }
    }

    /// Answers like Google's server, by its documentation. Ends the first connection after two requests.
    async fn stand_in() -> (ByokConfig, tokio::task::JoinHandle<Vec<Vec<Value>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let byok = ByokConfig { gemini_api_key: "key".into(), gemini_base_url: format!("http://{}", listener.local_addr().unwrap()), ..Default::default() };
        let server = tokio::spawn(async move {
            let mut heard = Vec::new();
            for connection in 0..2 {
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                let mut messages = Vec::new();
                let mut asked = 0;
                while let Some(Ok(Message::Text(text))) = socket.next().await {
                    let message: Value = serde_json::from_str(&text).unwrap();
                    let answers = if message.get("setup").is_some() {
                        vec![json!({ "setupComplete": {} })]
                    } else if message["realtimeInput"].get("video").is_some() {
                        vec![]
                    } else if connection == 1 {
                        vec![json!({ "serverContent": { "outputTranscription": { "text": "It is " } } }), json!({ "serverContent": { "outputTranscription": { "text": "noon." }, "turnComplete": true } })]
                    } else {
                        asked += 1;
                        vec![json!({ "toolCall": { "functionCalls": [{ "id": format!("c{asked}"), "name": "reply", "args": { "json": format!("{{\"done\":\"{asked}\"}}") } }] } })]
                    };
                    messages.push(message);
                    for answer in answers { socket.send(Message::binary(answer.to_string())).await.unwrap(); }
                    if asked == 2 || connection == 1 && messages.len() == 3 { break; }
                }
                heard.push(messages);
            }
            heard
        });
        (byok, server)
    }

    #[tokio::test]
    async fn results_go_back_to_the_call_and_a_broken_connection_is_replaced() {
        let (byok, server) = stand_in().await;
        let (session, first) = ask(None, &byok, &request("open mail", true), None).await.unwrap();
        assert_eq!(first, r#"{"done":"1"}"#);
        let (session, second) = ask(Some(session), &byok, &request("mail is open", false), None).await.unwrap();
        assert_eq!(second, r#"{"done":"2"}"#);
        let (tx, mut deltas) = mpsc::unbounded_channel();
        let (_, third) = ask(Some(session), &byok, &request("what time is it", true), Some(&tx)).await.unwrap();
        assert_eq!(third, r#"{"done":"It is noon."}"#);
        assert!(matches!(deltas.recv().await, Some(TurnDelta::Text(t)) if t == third));
        let heard = server.await.unwrap();
        assert_eq!(heard[0][0]["setup"]["model"], "models/gemini-4-live");
        assert_eq!(heard[0][2]["realtimeInput"]["text"], "open mail");
        assert_eq!(heard[0][4]["toolResponse"]["functionResponses"][0]["id"], "c1");
        assert_eq!(heard[0][4]["toolResponse"]["functionResponses"][0]["response"]["result"], "mail is open");
        assert_eq!(heard[1][2]["realtimeInput"]["text"], "what time is it");
    }

    #[test]
    fn knows_the_models_that_can_do_tasks_live() {
        for live in ["gemini-4-live", "gemini-3.8-live", "gemini-3.8-live-extended-thinking", "gemini-3.1-flash-live-preview", "gemini-live-1"] { assert!(is_live_model(live), "{live}"); }
        for other in ["gemini-helium", "gemini-4-live-translate", "gemini-transcribe-live-1", "gemini-live-duplex-1", "gpt-live-1.2"] { assert!(!is_live_model(other), "{other}"); }
    }
}

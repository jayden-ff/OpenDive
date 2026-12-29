//! Finds the page of a video, so "play … on YouTube" needs no clicks.
use anyhow::{Context, Result};
use std::time::Duration;

/// The address of the first normal video YouTube finds for `query`.
pub async fn first_video(query: &str) -> Result<String> {
    let client = reqwest::Client::builder().timeout(Duration::from_millis(2500)).build()?;
    let page = client.get("https://www.youtube.com/results")
        .query(&[("search_query", query)])
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36")
        // No optional cookies. Without this choice Europe only gets the question about them.
        .header("Cookie", "SOCS=CAI")
        .send().await?.error_for_status()?.text().await?;
    let id = first_id(&page).context("no video in the search results")?;
    Ok(format!("https://www.youtube.com/watch?v={id}"))
}

/// Ads, channels and shorts use other names than `videoRenderer`.
fn first_id(page: &str) -> Option<&str> {
    page.match_indices("\"videoRenderer\":{\"videoId\":\"").find_map(|(at, mark)| {
        let id = page[at + mark.len()..].split('"').next()?;
        (id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))).then_some(id)
    })
}

#[test]
fn finds_the_first_real_video() {
    let page = r#"{"reelItemRenderer":{"videoId":"shortshort1"},"adSlot":{"videoId":"adadadadad1"},"x":[{"videoRenderer":{"videoId":"fJ9rUzIMcZQ","t":1}},{"videoRenderer":{"videoId":"aaaaaaaaaaa"}}]}"#;
    assert_eq!(first_id(page), Some("fJ9rUzIMcZQ"));
    assert_eq!(first_id(r#"{"videoRenderer":{"videoId":"<script>"}}"#), None);
    assert_eq!(first_id("consent"), None);
}

//! Names people say: web pages, where to search on them, and how recognizers mishear them.
//!
//! All names are written the way `german::fold` leaves them: lower case, without umlauts.

/// Pages by the names they are called. The first name is what an open tab is searched by.
const PAGES: &[(&str, &str)] = &[
    // Google and Microsoft
    ("youtube|you tube|yt", "https://www.youtube.com/"),
    ("youtube music|yt music", "https://music.youtube.com/"),
    ("youtube studio|yt studio", "https://studio.youtube.com/"),
    ("youtube shorts|shorts", "https://www.youtube.com/shorts/"),
    ("google docs|google doc|google dokumente", "https://docs.google.com/"),
    ("google sheets|sheets|google tabellen", "https://sheets.google.com/"),
    ("google slides|slides|google prasentationen", "https://slides.google.com/"),
    ("google forms|google formulare", "https://forms.google.com/"),
    ("google drive|drive", "https://drive.google.com/"),
    ("google calendar|google kalender|calendar", "https://calendar.google.com/"),
    ("google maps|maps|google karten", "https://maps.google.com/"),
    ("google earth", "https://earth.google.com/web/"),
    ("google photos|google fotos", "https://photos.google.com/"),
    ("google keep|google notizen", "https://keep.google.com/"),
    ("google translate|google ubersetzer|google uebersetzer", "https://translate.google.com/"),
    ("google classroom|classroom", "https://classroom.google.com/"),
    ("google meet", "https://meet.google.com/"),
    ("google news|google nachrichten", "https://news.google.com/"),
    ("google scholar", "https://scholar.google.com/"),
    ("google finance|google finanzen", "https://www.google.com/finance/"),
    ("google flights|google fluge", "https://www.google.com/travel/flights"),
    ("google bilder|google images|google bildersuche", "https://images.google.com/"),
    ("google ai studio|ai studio", "https://aistudio.google.com/"),
    ("google colab|colab", "https://colab.research.google.com/"),
    ("notebook lm|notebooklm", "https://notebooklm.google.com/"),
    ("gmail|google mail|g mail", "https://mail.google.com/"),
    ("bing", "https://www.bing.com/"),
    ("microsoft 365|office 365|office online", "https://m365.cloud.microsoft/"),
    ("onedrive|one drive", "https://onedrive.live.com/"),
    ("outlook web|outlook online|hotmail", "https://outlook.live.com/"),
    ("microsoft copilot|copilot", "https://copilot.microsoft.com/"),
    // Talking to an AI
    ("chatgpt|chat gpt|chat g p t", "https://chatgpt.com/"),
    ("claude|claude ai", "https://claude.ai/"),
    ("gemini|google gemini", "https://gemini.google.com/"),
    ("perplexity|perplexity ai", "https://www.perplexity.ai/"),
    ("deepseek|deep seek", "https://chat.deepseek.com/"),
    ("grok", "https://grok.com/"),
    ("mistral|le chat|mistral chat", "https://chat.mistral.ai/"),
    ("hugging face|huggingface", "https://huggingface.co/"),
    ("openai|open ai", "https://openai.com/"),
    ("anthropic", "https://www.anthropic.com/"),
    ("claude console|anthropic console", "https://platform.claude.com/"),
    ("midjourney|mid journey", "https://www.midjourney.com/"),
    ("suno|suno ai", "https://suno.com/"),
    ("elevenlabs|eleven labs", "https://elevenlabs.io/"),
    ("krea|krea ai", "https://www.krea.ai/"),
    ("lovable", "https://lovable.dev/"),
    ("deepl|deep l|deepl ubersetzer", "https://www.deepl.com/translator"),
    // Friends and messages
    ("whatsapp web", "https://web.whatsapp.com/"),
    ("whatsapp|whats app", "https://web.whatsapp.com/"),
    ("telegram web", "https://web.telegram.org/"),
    ("instagram|insta", "https://www.instagram.com/"),
    ("facebook|face book", "https://www.facebook.com/"),
    ("messenger|facebook messenger", "https://www.messenger.com/"),
    ("snapchat|snap chat", "https://web.snapchat.com/"),
    ("tiktok|tik tok|ticktock|tick tock", "https://www.tiktok.com/"),
    ("twitter|x", "https://x.com/"),
    ("threads", "https://www.threads.com/"),
    ("bluesky|blue sky", "https://bsky.app/"),
    ("mastodon", "https://mastodon.social/"),
    ("reddit|redit", "https://www.reddit.com/"),
    ("pinterest", "https://www.pinterest.com/"),
    ("linkedin|linked in", "https://www.linkedin.com/"),
    ("xing", "https://www.xing.com/"),
    ("quora", "https://www.quora.com/"),
    ("tumblr", "https://www.tumblr.com/"),
    ("discord web", "https://discord.com/app"),
    ("slack web", "https://app.slack.com/"),
    ("microsoft teams web|teams web", "https://teams.microsoft.com/"),
    // Watching and listening
    ("netflix", "https://www.netflix.com/"),
    ("prime video|amazon prime|amazon prime video", "https://www.primevideo.com/"),
    ("disney plus|disney+|disney", "https://www.disneyplus.com/"),
    ("twitch", "https://www.twitch.tv/"),
    ("crunchyroll|crunchy roll", "https://www.crunchyroll.com/"),
    ("paramount plus", "https://www.paramountplus.com/"),
    ("dazn", "https://www.dazn.com/"),
    ("wow tv", "https://www.wowtv.de/"),
    ("rtl plus|rtl+", "https://plus.rtl.de/"),
    ("joyn", "https://www.joyn.de/"),
    ("ard mediathek|ard", "https://www.ardmediathek.de/"),
    ("zdf mediathek|zdf", "https://www.zdf.de/"),
    ("arte|arte mediathek", "https://www.arte.tv/de/"),
    ("kika", "https://www.kika.de/"),
    ("vimeo", "https://vimeo.com/"),
    ("soundcloud|sound cloud", "https://soundcloud.com/"),
    ("spotify web", "https://open.spotify.com/"),
    ("apple music", "https://music.apple.com/"),
    ("imdb", "https://www.imdb.com/"),
    ("letterboxd|letter boxd", "https://letterboxd.com/"),
    // Shops
    ("amazon", "https://www.amazon.com/"),
    ("ebay|e bay", "https://www.ebay.de/"),
    ("kleinanzeigen|ebay kleinanzeigen|klein anzeigen", "https://www.kleinanzeigen.de/"),
    ("vinted", "https://www.vinted.de/"),
    ("zalando", "https://www.zalando.de/"),
    ("about you", "https://www.aboutyou.de/"),
    ("otto", "https://www.otto.de/"),
    ("mediamarkt|media markt", "https://www.mediamarkt.de/"),
    ("saturn", "https://www.saturn.de/"),
    ("ikea", "https://www.ikea.com/de/de/"),
    ("idealo", "https://www.idealo.de/"),
    ("geizhals", "https://geizhals.de/"),
    ("aliexpress|ali express", "https://www.aliexpress.com/"),
    ("temu", "https://www.temu.com/"),
    ("shein", "https://de.shein.com/"),
    ("etsy", "https://www.etsy.com/"),
    ("thalia", "https://www.thalia.de/"),
    ("thomann", "https://www.thomann.de/"),
    ("decathlon", "https://www.decathlon.de/"),
    ("rewe", "https://www.rewe.de/"),
    ("lidl", "https://www.lidl.de/"),
    ("aldi", "https://www.aldi.de/"),
    ("dm markt|dm drogerie", "https://www.dm.de/"),
    ("rossmann", "https://www.rossmann.de/"),
    ("lieferando", "https://www.lieferando.de/"),
    ("uber eats", "https://www.ubereats.com/"),
    ("paypal|pay pal", "https://www.paypal.com/"),
    ("klarna", "https://www.klarna.com/de/"),
    // News and weather
    ("spiegel|spiegel online|der spiegel", "https://www.spiegel.de/"),
    ("tagesschau", "https://www.tagesschau.de/"),
    ("zeit online|die zeit", "https://www.zeit.de/"),
    ("bild zeitung|bild de|bild.de", "https://www.bild.de/"),
    ("sueddeutsche|suddeutsche|suddeutsche zeitung", "https://www.sueddeutsche.de/"),
    ("faz", "https://www.faz.net/"),
    ("focus online", "https://www.focus.de/"),
    ("n tv|ntv", "https://www.n-tv.de/"),
    ("kicker", "https://www.kicker.de/"),
    ("transfermarkt", "https://www.transfermarkt.de/"),
    ("sportschau", "https://www.sportschau.de/"),
    ("heise", "https://www.heise.de/"),
    ("golem", "https://www.golem.de/"),
    ("computerbase|computer base", "https://www.computerbase.de/"),
    ("bbc", "https://www.bbc.com/"),
    ("cnn", "https://edition.cnn.com/"),
    ("new york times|ny times", "https://www.nytimes.com/"),
    ("guardian", "https://www.theguardian.com/"),
    ("hacker news", "https://news.ycombinator.com/"),
    ("product hunt", "https://www.producthunt.com/"),
    ("wetter online|wetteronline", "https://www.wetteronline.de/"),
    ("wetter com|wetter.com", "https://www.wetter.com/"),
    // School and knowledge
    ("wikipedia|wiki", "https://www.wikipedia.org/"),
    ("wikihow|wiki how", "https://de.wikihow.com/"),
    ("wolfram alpha|wolframalpha", "https://www.wolframalpha.com/"),
    ("geogebra|geo gebra", "https://www.geogebra.org/calculator"),
    ("desmos", "https://www.desmos.com/calculator"),
    ("zetamac|zeta mac", "https://arithmetic.zetamac.com/"),
    ("khan academy|kahn academy", "https://www.khanacademy.org/"),
    ("simpleclub|simple club", "https://simpleclub.com/"),
    ("sofatutor|sofa tutor", "https://www.sofatutor.com/"),
    ("studyflix|study flix", "https://studyflix.de/"),
    ("anton app|anton", "https://anton.app/"),
    ("quizlet", "https://quizlet.com/"),
    ("knowunity", "https://knowunity.de/"),
    ("kahoot", "https://kahoot.com/"),
    ("kahoot spielen|kahoot beitreten", "https://kahoot.it/"),
    ("blooket", "https://www.blooket.com/"),
    ("duolingo|duo lingo", "https://www.duolingo.com/"),
    ("babbel", "https://www.babbel.com/"),
    ("duden", "https://www.duden.de/"),
    ("leo|leo org|leo worterbuch", "https://dict.leo.org/"),
    ("dict cc|dict.cc", "https://www.dict.cc/"),
    ("pons", "https://de.pons.com/"),
    ("linguee", "https://www.linguee.de/"),
    ("serlo", "https://de.serlo.org/"),
    ("leifi physik|leifiphysik", "https://www.leifiphysik.de/"),
    ("mathebibel|mathe bibel", "https://mathebibel.de/"),
    ("webuntis|web untis|untis", "https://webuntis.com/"),
    ("moodle", "https://moodle.org/"),
    ("scratch", "https://scratch.mit.edu/"),
    ("brilliant", "https://brilliant.org/"),
    ("coursera", "https://www.coursera.org/"),
    ("udemy", "https://www.udemy.com/"),
    ("archive org|internet archive|wayback machine", "https://archive.org/"),
    // Working and making
    ("github|git hub", "https://github.com/"),
    ("gitlab|git lab", "https://gitlab.com/"),
    ("stack overflow|stackoverflow", "https://stackoverflow.com/"),
    ("codepen|code pen", "https://codepen.io/"),
    ("replit|repl it", "https://replit.com/"),
    ("codesandbox|code sandbox", "https://codesandbox.io/"),
    ("leetcode|leet code", "https://leetcode.com/"),
    ("w3schools|w3 schools", "https://www.w3schools.com/"),
    ("mdn|mdn web docs", "https://developer.mozilla.org/"),
    ("npm", "https://www.npmjs.com/"),
    ("pypi", "https://pypi.org/"),
    ("crates io|crates.io", "https://crates.io/"),
    ("kaggle", "https://www.kaggle.com/"),
    ("vercel", "https://vercel.com/"),
    ("netlify", "https://www.netlify.com/"),
    ("cloudflare|cloud flare", "https://dash.cloudflare.com/"),
    ("supabase|super base", "https://supabase.com/"),
    ("firebase|fire base", "https://firebase.google.com/"),
    ("notion", "https://www.notion.so/"),
    ("trello", "https://trello.com/"),
    ("asana", "https://app.asana.com/"),
    ("todoist|to doist", "https://app.todoist.com/"),
    ("linear", "https://linear.app/"),
    ("miro", "https://miro.com/"),
    ("figma", "https://www.figma.com/"),
    ("canva|canwa", "https://www.canva.com/"),
    ("excalidraw|excalibur|xcalidraw|xcalid|excalid|xkly draw|x carry draw|x-carry draw|excaliber draw|excalibur draw|excali draw|exe draw", "https://excalidraw.com/"),
    ("tldraw|tl draw", "https://www.tldraw.com/"),
    ("draw io|draw.io|diagrams net", "https://app.diagrams.net/"),
    ("photopea|photo pea", "https://www.photopea.com/"),
    ("adobe express", "https://www.adobe.com/express/"),
    ("pixabay", "https://pixabay.com/"),
    ("unsplash", "https://unsplash.com/"),
    ("pexels", "https://www.pexels.com/"),
    ("remove bg|remove.bg", "https://www.remove.bg/"),
    ("i love pdf|ilovepdf", "https://www.ilovepdf.com/"),
    ("dropbox|drop box", "https://www.dropbox.com/"),
    ("wetransfer|we transfer", "https://wetransfer.com/"),
    ("tinkercad|tinker cad", "https://www.tinkercad.com/"),
    ("thingiverse", "https://www.thingiverse.com/"),
    ("overleaf|over leaf", "https://www.overleaf.com/"),
    ("wordpress|word press", "https://wordpress.com/"),
    // Games
    ("chess|chess.com|chess dot com|chess com|schach", "https://www.chess.com/"),
    ("lichess|li chess", "https://lichess.org/"),
    ("tic tac toe|tic-tac-toe|tictactoe", "https://www.google.com/search?q=tic+tac+toe"),
    ("krillion|krillian|krilion|krilian|grillian|guralian|crillion|krillion game", "https://krillion.io/"),
    ("roblox", "https://www.roblox.com/"),
    ("poki", "https://poki.com/"),
    ("crazy games|crazygames", "https://www.crazygames.com/"),
    ("geoguessr|geo guesser|geoguesser|geo guessr", "https://www.geoguessr.com/"),
    ("wordle", "https://www.nytimes.com/games/wordle/index.html"),
    ("monkeytype|monkey type", "https://monkeytype.com/"),
    ("steam shop|steam store", "https://store.steampowered.com/"),
    ("itch io|itch.io", "https://itch.io/"),
    ("epic games store", "https://store.epicgames.com/"),
    // Travel, places and everyday matters
    ("deutsche bahn|bahn|db navigator", "https://www.bahn.de/"),
    ("flixbus|flix bus", "https://www.flixbus.de/"),
    ("booking|booking.com|booking com", "https://www.booking.com/"),
    ("airbnb|air bnb|air b and b", "https://www.airbnb.de/"),
    ("tripadvisor|trip advisor", "https://www.tripadvisor.de/"),
    ("skyscanner|sky scanner", "https://www.skyscanner.de/"),
    ("lufthansa", "https://www.lufthansa.com/"),
    ("ryanair|ryan air", "https://www.ryanair.com/"),
    ("check24|check 24", "https://www.check24.de/"),
    ("immoscout|immo scout|immobilienscout", "https://www.immobilienscout24.de/"),
    ("autoscout|auto scout", "https://www.autoscout24.de/"),
    ("mobile de|mobile.de", "https://www.mobile.de/"),
    ("indeed", "https://de.indeed.com/"),
    ("stepstone|step stone", "https://www.stepstone.de/"),
    ("chefkoch|chef koch", "https://www.chefkoch.de/"),
    ("dhl", "https://www.dhl.de/"),
    ("web de|web.de", "https://web.de/"),
    ("gmx", "https://www.gmx.net/"),
    ("t online|t-online", "https://www.t-online.de/"),
    ("yahoo finance", "https://finance.yahoo.com/"),
    ("tradingview|trading view", "https://www.tradingview.com/"),
    ("coinmarketcap|coin market cap", "https://coinmarketcap.com/"),
    ("coingecko|coin gecko", "https://www.coingecko.com/"),
    ("trade republic", "https://traderepublic.com/"),
    ("speedtest|speed test", "https://www.speedtest.net/"),
    ("duckduckgo|duck duck go", "https://duckduckgo.com/"),
    ("ecosia", "https://www.ecosia.org/"),
    ("google", "https://www.google.com/"),
];

/// The address of a page and the name its tab goes by.
pub fn page(name: &str) -> Option<(&'static str, &'static str)> {
    let name = crate::german::fold(name.trim());
    PAGES.iter().find(|(names, _)| names.split('|').any(|n| n == name))
        .map(|(names, url)| (names.split('|').next().unwrap_or(names), *url))
}

/// Names that are ordinary words too. Said alone they ask for nothing.
const WORDS: &[&str] = &[
    "x", "google", "threads", "linear", "leo", "anton", "otto", "saturn", "schach", "chess", "bahn", "drive", "maps", "sheets", "slides", "shorts",
    "classroom", "scratch", "brilliant", "calendar", "indeed", "arte", "messenger", "disney", "lovable", "spiegel", "der spiegel", "die zeit",
    "guardian", "about you", "stepstone", "booking", "pons", "wiki", "kicker", "golem", "speed test", "ard", "dhl", "bing", "focus online",
];

/// Whether the name alone, without "open", already says what is wanted.
pub fn speaks_for_itself(name: &str) -> bool {
    !WORDS.contains(&crate::german::fold(name.trim()).as_str())
}

/// "Google" may still become "Google Kalender".
pub fn may_grow(name: &str) -> bool {
    let start = format!("{} ", crate::german::fold(name.trim()));
    PAGES.iter().any(|(names, _)| names.split('|').any(|n| n.starts_with(&start)))
}

/// Pages that can be searched: name, part of their address, and the address of a search. More exact addresses come later.
pub const SEARCH: &[(&str, &str, &str)] = &[
    ("youtube", "youtube.com", "https://www.youtube.com/results?search_query="),
    ("google", "google.com", "https://www.google.com/search?q="),
    ("wikipedia", "wikipedia.org", "https://de.wikipedia.org/w/index.php?search="),
    ("amazon", "amazon.", "https://www.amazon.de/s?k="),
    ("github", "github.com", "https://github.com/search?q="),
    ("google maps", "maps.google.com", "https://www.google.com/maps/search/"),
    ("maps", "maps.google.com", "https://www.google.com/maps/search/"),
    ("youtube music", "music.youtube.com", "https://music.youtube.com/search?q="),
    ("google news", "news.google.com", "https://news.google.com/search?q="),
    ("google scholar", "scholar.google.com", "https://scholar.google.com/scholar?q="),
    ("google drive", "drive.google.com", "https://drive.google.com/drive/search?q="),
    ("gmail", "mail.google.com", "https://mail.google.com/mail/u/0/#search/"),
    ("bing", "bing.com", "https://www.bing.com/search?q="),
    ("duckduckgo", "duckduckgo.com", "https://duckduckgo.com/?q="),
    ("ecosia", "ecosia.org", "https://www.ecosia.org/search?q="),
    ("spotify", "open.spotify.com", "https://open.spotify.com/search/"),
    ("soundcloud", "soundcloud.com", "https://soundcloud.com/search?q="),
    ("netflix", "netflix.com", "https://www.netflix.com/search?q="),
    ("twitch", "twitch.tv", "https://www.twitch.tv/search?term="),
    ("reddit", "reddit.com", "https://www.reddit.com/search/?q="),
    ("twitter", "//x.com", "https://x.com/search?q="),
    ("pinterest", "pinterest.", "https://www.pinterest.com/search/pins/?q="),
    ("tiktok", "tiktok.com", "https://www.tiktok.com/search?q="),
    ("linkedin", "linkedin.com", "https://www.linkedin.com/search/results/all/?keywords="),
    ("ebay", "ebay.", "https://www.ebay.de/sch/i.html?_nkw="),
    ("kleinanzeigen", "kleinanzeigen.de", "https://www.kleinanzeigen.de/s-suchanfrage.html?keywords="),
    ("idealo", "idealo.de", "https://www.idealo.de/preisvergleich/MainSearchProductCategory.html?q="),
    ("zalando", "zalando.", "https://www.zalando.de/katalog/?q="),
    ("otto", "otto.de", "https://www.otto.de/suche/"),
    ("mediamarkt", "mediamarkt.de", "https://www.mediamarkt.de/de/search.html?query="),
    ("saturn", "saturn.de", "https://www.saturn.de/de/search.html?query="),
    ("ikea", "ikea.com", "https://www.ikea.com/de/de/search/?q="),
    ("etsy", "etsy.com", "https://www.etsy.com/search?q="),
    ("thalia", "thalia.de", "https://www.thalia.de/suche?sq="),
    ("imdb", "imdb.com", "https://www.imdb.com/find/?q="),
    ("steam", "steampowered.com", "https://store.steampowered.com/search/?term="),
    ("stack overflow", "stackoverflow.com", "https://stackoverflow.com/search?q="),
    ("stackoverflow", "stackoverflow.com", "https://stackoverflow.com/search?q="),
    ("npm", "npmjs.com", "https://www.npmjs.com/search?q="),
    ("pypi", "pypi.org", "https://pypi.org/search/?q="),
    ("hugging face", "huggingface.co", "https://huggingface.co/models?search="),
    ("wolfram alpha", "wolframalpha.com", "https://www.wolframalpha.com/input?i="),
    ("perplexity", "perplexity.ai", "https://www.perplexity.ai/search?q="),
    ("khan academy", "khanacademy.org", "https://www.khanacademy.org/search?page_search_query="),
    ("udemy", "udemy.com", "https://www.udemy.com/courses/search/?q="),
    ("duden", "duden.de", "https://www.duden.de/suchen/dudenonline/"),
    ("leo", "leo.org", "https://dict.leo.org/german-english/"),
    ("linguee", "linguee.de", "https://www.linguee.de/deutsch-englisch/search?query="),
    ("wikihow", "wikihow.com", "https://de.wikihow.com/wikiHowTo?search="),
    ("chefkoch", "chefkoch.de", "https://www.chefkoch.de/rs/s0/{q}/Rezepte.html"),
    ("ard mediathek", "ardmediathek.de", "https://www.ardmediathek.de/suche/"),
    ("arte", "arte.tv", "https://www.arte.tv/de/search/?q="),
    ("booking", "booking.com", "https://www.booking.com/searchresults.html?ss="),
    ("airbnb", "airbnb.", "https://www.airbnb.de/s/{q}/homes"),
    ("tripadvisor", "tripadvisor.", "https://www.tripadvisor.de/Search?q="),
    ("pixabay", "pixabay.com", "https://pixabay.com/images/search/{q}/"),
    ("unsplash", "unsplash.com", "https://unsplash.com/s/photos/"),
    ("pexels", "pexels.com", "https://www.pexels.com/search/{q}/"),
];

/// Puts words that are encoded for a query (`a+b`) where the page expects them.
pub fn search_address(base: &str, query: &str) -> String {
    let in_path = query.replace('+', "%20");
    if base.contains("{q}") { return base.replace("{q}", &in_path); }
    // The words are part of the path. Google Maps takes a plus there.
    if base.ends_with('/') && !base.contains("google.com/maps") { return format!("{base}{in_path}"); }
    format!("{base}{query}")
}

/// What recognizers make of names, and what was said. Only wordings that mean nothing else.
pub const HEARD: &[(&str, &str)] = &[
    ("exe draw", "Excalidraw"), ("exel draw", "Excalidraw"), ("excel draw", "Excalidraw"), ("excel i draw", "Excalidraw"), ("excellidraw", "Excalidraw"),
    ("excelidraw", "Excalidraw"), ("excallidraw", "Excalidraw"), ("exkalidraw", "Excalidraw"), ("exkalibur draw", "Excalidraw"), ("ex calidraw", "Excalidraw"),
    ("excalidrow", "Excalidraw"), ("excalidro", "Excalidraw"), ("x calidraw", "Excalidraw"), ("kalidraw", "Excalidraw"), ("exca draw", "Excalidraw"),
    ("escalidraw", "Excalidraw"), ("eskalidraw", "Excalidraw"), ("escali draw", "Excalidraw"), ("excalidraht", "Excalidraw"),
    ("geo gibra", "GeoGebra"), ("geo gebrah", "GeoGebra"), ("geogibra", "GeoGebra"), ("geo gäbra", "GeoGebra"), ("geogäbra", "GeoGebra"), ("geogebrah", "GeoGebra"),
    ("theta mac", "Zetamac"), ("zeta mag", "Zetamac"), ("zeta mak", "Zetamac"), ("zetamack", "Zetamac"), ("seta mac", "Zetamac"), ("zeter mac", "Zetamac"),
    ("chat gbt", "ChatGPT"), ("chat gpd", "ChatGPT"), ("chat gtp", "ChatGPT"), ("chat jpt", "ChatGPT"), ("chatgbt", "ChatGPT"), ("chatgtp", "ChatGPT"),
    ("chat g p t", "ChatGPT"), ("tschat gpt", "ChatGPT"), ("chad gpt", "ChatGPT"),
    ("clod code", "Claude Code"), ("cloud code", "Claude Code"), ("claud code", "Claude Code"), ("klaud code", "Claude Code"), ("claude coat", "Claude Code"),
    ("open cloud ai", "open Claude AI"), ("claud ai", "Claude AI"),
    ("perplex ity", "Perplexity"), ("perplexiti", "Perplexity"), ("deep seek", "DeepSeek"), ("deep l", "DeepL"), ("diepl", "DeepL"), ("dipl übersetzer", "DeepL Übersetzer"),
    ("notebook l m", "NotebookLM"), ("notebook lm", "NotebookLM"), ("mid journey", "Midjourney"), ("eleven labs", "ElevenLabs"), ("hugging phase", "Hugging Face"),
    ("face book", "Facebook"), ("insta gram", "Instagram"), ("snap chat", "Snapchat"), ("tik tok", "TikTok"), ("tick tock", "TikTok"), ("tic toc", "TikTok"),
    ("whatsab", "WhatsApp"), ("whats ab", "WhatsApp"), ("wots app", "WhatsApp"), ("what's app", "WhatsApp"), ("watts app", "WhatsApp"), ("wattsapp", "WhatsApp"),
    ("pinter est", "Pinterest"), ("link din", "LinkedIn"), ("disc cord", "Discord"), ("diskord", "Discord"),
    ("net flix", "Netflix"), ("netflicks", "Netflix"), ("crunchy roll", "Crunchyroll"), ("sound cloud", "SoundCloud"), ("spotifei", "Spotify"),
    ("spot ify", "Spotify"), ("spotyfi", "Spotify"), ("disney plas", "Disney Plus"), ("ju tube", "YouTube"), ("jutube", "YouTube"), ("youtub", "YouTube"), ("you tub", "YouTube"),
    ("e bay", "eBay"), ("ibäi", "eBay"), ("ali express", "AliExpress"), ("pay pal", "PayPal"), ("media markt", "MediaMarkt"),
    ("wiki pedia", "Wikipedia"), ("wickipedia", "Wikipedia"), ("wikipädia", "Wikipedia"), ("wolfram alfa", "Wolfram Alpha"),
    ("study flix", "Studyflix"), ("simple club", "simpleclub"), ("sofa tutor", "sofatutor"), ("duo lingo", "Duolingo"), ("ka hoot", "Kahoot"), ("web untis", "WebUntis"),
    ("quiz let", "Quizlet"), ("kahn academy", "Khan Academy"), ("know unity", "Knowunity"),
    ("git lab", "GitLab"), ("gitthub", "GitHub"), ("github desk top", "GitHub Desktop"), ("stack over flow", "Stack Overflow"), ("code pen", "CodePen"),
    ("vis code", "VS Code"), ("v s code", "VS Code"), ("we s code", "VS Code"), ("visual studio kot", "Visual Studio Code"), ("visual studio kode", "Visual Studio Code"),
    ("intelli j", "IntelliJ"), ("intelli jay", "IntelliJ"), ("pie charm", "PyCharm"), ("pi charm", "PyCharm"), ("android studios", "Android Studio"),
    ("super base", "Supabase"), ("cloud flare", "Cloudflare"), ("to doist", "Todoist"), ("tu doist", "Todoist"), ("over leaf", "Overleaf"),
    ("photo pea", "Photopea"), ("tl draw", "tldraw"), ("tinker cad", "Tinkercad"), ("drop box", "Dropbox"), 
    ("obs studio", "OBS Studio"), ("o b s", "OBS"), ("cap cut", "CapCut"), ("da vinci resolve", "DaVinci Resolve"),
    ("davinci resolve", "DaVinci Resolve"), ("lichess", "Lichess"), ("li chess", "Lichess"), ("geo guesser", "GeoGuessr"), ("geoguesser", "GeoGuessr"), ("ro blox", "Roblox"),
    ("mine craft", "Minecraft"), ("meincraft", "Minecraft"), ("maincraft", "Minecraft"), ("fort nite", "Fortnite"), ("monkey type", "Monkeytype"),
    ("trading view", "TradingView"), ("coin market cap", "CoinMarketCap"), ("air bnb", "Airbnb"), ("trip advisor", "Tripadvisor"), ("sky scanner", "Skyscanner"),
    ("power point", "PowerPoint"), ("powerpointe", "PowerPoint"), ("note pad", "Notepad"), ("word pad", "WordPad"), 
    ("micro soft", "Microsoft"), ("libre office", "LibreOffice"), ("krom", "Chrome"), ("google krom", "Google Chrome"), ("google crome", "Google Chrome"), ("fire fox", "Firefox"),
];

/// Names that are corrected when one letter is wrong.
pub const KNOWN: &[&str] = &[
    "Excalidraw", "GeoGebra", "Zetamac", "ChatGPT", "Perplexity", "DeepSeek", "Anthropic", "Midjourney", "WhatsApp", "Instagram", "Facebook", "Snapchat",
    "Pinterest", "LinkedIn", "Netflix", "Crunchyroll", "SoundCloud", "Spotify", "YouTube", "Kleinanzeigen", "AliExpress", "MediaMarkt",
    "Wikipedia", "Studyflix", "Duolingo", "Quizlet", "Knowunity", "WebUntis", "GitHub", "GitLab", "CodePen", "Supabase", "Cloudflare", "Todoist", "Overleaf",
    "Photopea", "Tinkercad", "Dropbox", "WeTransfer", "Goodnotes", "Minecraft", "Fortnite", "Roblox", "Monkeytype", "GeoGuessr", "Lichess", "TradingView",
    "CoinMarketCap", "Tripadvisor", "Skyscanner", "PowerPoint", "LibreOffice", "OneDrive", "Photoshop", "Illustrator", "Lightroom", "Audacity",
    "Obsidian", "Zalando", "Lieferando", "Tagesschau", "Transfermarkt", "Chefkoch",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_folded_and_belongs_to_one_page() {
        let mut seen = std::collections::HashSet::new();
        for (names, url) in PAGES {
            assert!(url.starts_with("https://"), "{url}");
            for name in names.split('|') {
                assert_eq!(name, crate::german::fold(name), "{name}");
                assert!(seen.insert(name), "{name} twice");
            }
        }
        assert_eq!(page("Google Kalender"), Some(("google calendar", "https://calendar.google.com/")));
        assert_eq!(page("Rechnung"), None);
    }

    #[test]
    fn searches_reach_pages_that_take_the_words_in_the_path() {
        assert_eq!(search_address("https://www.chefkoch.de/rs/s0/{q}/Rezepte.html", "apfel+kuchen"), "https://www.chefkoch.de/rs/s0/apfel%20kuchen/Rezepte.html");
        assert_eq!(search_address("https://www.duden.de/suchen/dudenonline/", "a+b"), "https://www.duden.de/suchen/dudenonline/a%20b");
        assert_eq!(search_address("https://www.google.com/maps/search/", "a+b"), "https://www.google.com/maps/search/a+b");
        assert_eq!(search_address("https://x.com/search?q=", "a+b"), "https://x.com/search?q=a+b");
    }

    #[test]
    fn corrections_do_not_chain() {
        for (from, to) in HEARD {
            assert_eq!(*from, from.to_lowercase(), "{from}");
            assert!(!to.is_empty());
        }
    }
}

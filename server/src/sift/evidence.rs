//! What counts as evidence, and how many points it is worth.
//!
//! The AI only names what a page or a person is and what it shows. Whether
//! that proves anything is decided here, with the same rules for every country
//! and every side: information counts where it begins, with those who measured,
//! counted, decided, studied or lived it. Whoever passes it on is a lead to it.

use serde_json::{json, Value};

use super::videos::Line;

/// The types of a primary source. `estimate` is one calculated from data with
/// a published method. An estimate without one, a study that is not peer
/// reviewed, an index of judgements, a report, an opinion and what a government
/// or a company says beyond its own acts are not here.
const PRIMARY: [&str; 5] = ["data", "document", "peer_reviewed", "estimate", "first_hand"];
/// Those that can decide an interpretation or a prediction. A document and a
/// witness prove what was decided or lived, not why, and not what follows.
const MEASURED: [&str; 3] = ["data", "peer_reviewed", "estimate"];
/// The most pages kept for a claim.
const PAGES: usize = 5;
/// The shortest quote that is looked for, in letters. A Chinese character
/// says about as much as two.
const SHORTEST: usize = 12;

/// The type of a page that the AI named for a claim. One that somebody else
/// published than who made the evidence shows what they chose of it, such as
/// a witness's words in an article. It passes that on, and is a report.
pub fn page_type(link: &Value) -> Value {
    if is_primary(link) && link["published_by"] == "other" { json!("report") } else { link["type"].clone() }
}

pub fn is_primary(source: &Value) -> bool {
    source["type"].as_str().is_some_and(|kind| PRIMARY.contains(&kind))
}

fn stated(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.trim().is_empty())
}

/// Whether a page can decide a claim: a primary source that was opened, with
/// what makes it one.
fn decides(page: &Value) -> bool {
    is_primary(page) && page["opened"] == true && stated(&page["basis"])
}

/// The video's sources as the interface shows them: with which are primary.
pub fn shown_sources(mut sources: Vec<Value>) -> Value {
    for source in &mut sources {
        source["primary"] = json!(is_primary(source));
    }
    json!(sources)
}

/// The claims as the interface shows them: with which pages decide them.
pub fn shown_claims(mut claims: Vec<Value>) -> Value {
    for page in claims.iter_mut().filter_map(|claim| claim.pointer_mut("/check/links")?.as_array_mut()).flatten() {
        page["primary"] = json!(decides(page));
    }
    json!(claims)
}

/// What the pages found for a claim add up to.
pub fn verdict(pages: &[Value]) -> &'static str {
    let shows = |what: &str| pages.iter().any(|page| decides(page) && page["shows"] == what);
    match (shows("supports"), shows("partly"), shows("contradicts")) {
        (true, _, true) | (_, true, true) => "disputed",
        (_, _, true) => "false",
        (_, true, _) => "partly",
        (true, ..) => "confirmed",
        _ => "unverified",
    }
}

/// The check of a claim of this kind: its pages with those that decide it
/// first. The work of somebody who speaks in the video repeats what the video
/// says, so alone it supports a claim only partly. A document proves its own
/// words, whoever wrote it.
pub fn check(kind: &str, mut pages: Vec<Value>, finding: &str) -> Value {
    if kind != "fact" {
        for page in pages.iter_mut().filter(|page| !page["type"].as_str().is_some_and(|kind| MEASURED.contains(&kind))) {
            page["shows"] = json!("context");
        }
    }
    let independent = pages.iter().any(|page| decides(page) && page["own"] != true && page["shows"] == "supports");
    for page in pages.iter_mut().filter(|page| !independent && decides(page) && page["own"] == true && page["type"] != "document" && page["shows"] == "supports") {
        page["shows"] = json!("partly");
    }
    pages.sort_by_key(|page| (!decides(page), !is_primary(page)));
    pages.truncate(PAGES);
    json!({"verdict": verdict(&pages), "finding": finding, "links": pages})
}

/// The pages that can lead to the primary source of a claim that has none yet.
pub fn leads(claim: &Value) -> Vec<&Value> {
    let check = &claim["check"];
    if claim["kind"] != "fact" || check["verdict"] != "unverified" {
        return Vec::new();
    }
    check["links"].as_array().into_iter().flatten().filter(|page| page["shows"] != "context").collect()
}

/// How well a claim is backed: by the web check, or by the video itself when
/// no primary source was found.
fn backing(claim: &Value) -> &str {
    match claim["check"]["verdict"].as_str().unwrap_or("unverified") {
        "unverified" => claim["support"].as_str().unwrap_or("none"),
        verdict => verdict,
    }
}

/// The level of `research`, of 100: how well the claims are backed. The main
/// claim, which is the first, counts twice.
pub fn research(claims: &[Value]) -> f64 {
    let level = |claim: &Value| match backing(claim) {
        "confirmed" => 100.0,
        "strong" => 75.0,
        "partly" => 60.0,
        "partial" => 50.0,
        "disputed" => 40.0,
        "false" => 0.0,
        _ => 20.0,
    };
    let Some(main) = claims.first() else { return 50.0 };
    let average = (level(main) + claims.iter().map(level).sum::<f64>()) / (claims.len() + 1) as f64;
    if backing(main) == "false" { average.min(25.0) } else { average }.round()
}

/// The level of `sources`, of 100: how close the video's own sources are to
/// where the information begins.
pub fn sources(claims: &[Value], sources: &[Value]) -> f64 {
    if sources.is_empty() {
        // A video that shows everything itself needs no source.
        return if claims.iter().all(|claim| claim["support"] == "strong") { 50.0 } else { 20.0 };
    }
    let level = |source: &Value| match source["type"].as_str().unwrap_or("unnamed") {
        _ if is_primary(source) => 90.0,
        "report" if stated(&source["origin"]) => 50.0,
        "not_peer_reviewed" => 35.0,
        "opinion" | "statement" => 25.0,
        "report" => 20.0,
        "estimate_no_method" | "rating" => 15.0,
        _ => 5.0,
    };
    (sources.iter().map(level).sum::<f64>() / sources.len() as f64).round()
}

/// The level of `reasoning`, of 100: whether the main claim is established,
/// and whether the video deals with the evidence against it.
pub fn reasoning(claims: &[Value]) -> f64 {
    let Some(main) = claims.first() else { return 50.0 };
    let (fact, prediction) = (main["kind"] == "fact", main["kind"] == "prediction");
    let (level, strong) = match backing(main) {
        "false" => return 10.0,
        "confirmed" | "strong" => (if fact { 70.0 } else { 65.0 }, true),
        "partly" | "disputed" | "partial" => (if fact { 50.0 } else { 40.0 }, false),
        _ => (if fact { 35.0 } else { 10.0 }, false),
    };
    let against = match (stated(&main["counter"]), main["answered"] == true) {
        (true, true) => 20.0,
        (true, false) => 10.0,
        _ => 0.0,
    };
    let most = match () {
        // Nobody can know what is still to come, and an interpretation
        // presented as certain needs strong evidence.
        () if stated(&main["certain"]) && (prediction || !fact && !strong) => 20.0,
        () if prediction && against == 0.0 => 30.0,
        () => 100.0,
    };
    f64::min(level + against, most)
}

/// Only the letters and digits of a text, without the times in brackets that
/// the AI reads in the transcript.
fn letters(text: &str) -> String {
    let mut found = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('[') {
        found.push_str(&rest[..at]);
        rest = &rest[at..];
        match rest.find(']').filter(|end| *end > 1 && rest[1..*end].bytes().all(|byte| byte.is_ascii_digit())) {
            Some(end) => rest = &rest[end + 1..],
            None => {
                found.push('[');
                rest = &rest[1..];
            }
        }
    }
    found.push_str(rest);
    found.chars().filter(|letter| letter.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Keep only what the video really says. A claim keeps a quote for the evidence
/// against it, and one for its certainty, when the transcript has those words.
pub fn prove_quotes(claims: &mut Value, transcript: &[Line]) {
    let spoken: String = transcript.iter().map(|(_, _, text)| letters(text)).collect();
    let said = |quote: &Value| {
        let quote = letters(quote.as_str().unwrap_or_default());
        let length: usize = quote.chars().map(|letter| if letter >= '\u{2e80}' { 2 } else { 1 }).sum();
        length >= SHORTEST && spoken.contains(&quote)
    };
    for claim in claims.as_array_mut().into_iter().flatten() {
        for name in ["counter", "certain"] {
            if !said(&claim[name]) {
                claim[name] = json!("");
            }
        }
        claim["answered"] = json!(claim["answered"] == true && stated(&claim["counter"]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(kind: &str, shows: &str) -> Value {
        json!({"type": kind, "shows": shows, "opened": true, "basis": "A count of 2025", "url": format!("https://example.com/{kind}/{shows}")})
    }

    fn claim(kind: &str, support: &str, verdict: &str) -> Value {
        json!({"kind": kind, "support": support, "check": {"verdict": verdict}})
    }

    #[test]
    fn only_a_primary_source_decides_a_claim() {
        for kind in ["data", "document", "peer_reviewed", "estimate", "first_hand"] {
            assert_eq!(verdict(&[page(kind, "supports")]), "confirmed", "{kind}");
            assert_eq!(verdict(&[page(kind, "contradicts")]), "false", "{kind}");
        }
        for kind in ["statement", "report", "opinion", "not_peer_reviewed", "estimate_no_method", "rating", "unnamed", ""] {
            assert_eq!(verdict(&[page(kind, "supports"), page(kind, "contradicts")]), "unverified", "{kind}");
        }
    }

    #[test]
    fn what_somebody_else_published_is_a_report() {
        for kind in PRIMARY {
            let by = |who: &str| page_type(&json!({"type": kind, "published_by": who}));
            assert_eq!((by("maker"), by("holder"), by("other")), (json!(kind), json!(kind), json!("report")));
        }
        assert_eq!(page_type(&json!({"type": "statement", "published_by": "other"})), "statement");
    }

    #[test]
    fn the_speakers_own_work_confirms_nothing_alone() {
        let own = |kind: &str, shows: &str| {
            let mut page = page(kind, shows);
            page["own"] = json!(true);
            page
        };
        for kind in ["data", "peer_reviewed", "estimate", "first_hand"] {
            assert_eq!(check("fact", vec![own(kind, "supports")], "")["verdict"], "partly", "{kind}");
            assert_eq!(check("fact", vec![own(kind, "supports"), page("data", "supports")], "")["verdict"], "confirmed", "{kind}");
            assert_eq!(check("fact", vec![own(kind, "contradicts")], "")["verdict"], "false", "{kind}");
        }
        assert_eq!(check("fact", vec![own("document", "supports")], "")["verdict"], "confirmed", "a law stays a law");
    }

    #[test]
    fn an_official_explanation_does_not_decide_an_interpretation() {
        for kind in ["analysis", "prediction"] {
            for paper in ["document", "first_hand"] {
                let found = check(kind, vec![page(paper, "contradicts"), page(paper, "supports")], "");
                assert_eq!((&found["verdict"], &found["links"][0]["shows"], &found["links"][1]["shows"]), (&json!("unverified"), &json!("context"), &json!("context")), "{kind} {paper}");
            }
            for measured in ["data", "peer_reviewed", "estimate"] {
                assert_eq!(check(kind, vec![page(measured, "contradicts")], "")["verdict"], "false", "{kind} {measured}");
            }
        }
        assert_eq!(check("fact", vec![page("document", "contradicts")], "")["verdict"], "false");
    }

    #[test]
    fn a_page_that_was_not_opened_or_has_no_basis_decides_nothing() {
        let (mut closed, mut bare) = (page("data", "supports"), page("data", "supports"));
        closed["opened"] = json!(false);
        bare["basis"] = json!(" ");
        assert_eq!(verdict(&[closed, bare, page("data", "context")]), "unverified");
    }

    #[test]
    fn the_interface_is_told_which_sources_are_primary() {
        let sources = shown_sources(vec![json!({"type": "data"}), json!({"type": "report"})]);
        assert_eq!((&sources[0]["primary"], &sources[1]["primary"]), (&json!(true), &json!(false)));
        let mut closed = page("data", "supports");
        closed["opened"] = json!(false);
        let unchecked = json!({"claim": "Prices rose"});
        let claims = shown_claims(vec![json!({"check": check("fact", vec![page("data", "supports"), closed], "")}), unchecked.clone()]);
        assert_eq!((&claims[0]["check"]["links"][0]["primary"], &claims[0]["check"]["links"][1]["primary"]), (&json!(true), &json!(false)));
        assert_eq!(claims[1], unchecked, "an unchecked claim stays unchecked");
    }

    #[test]
    fn primary_sources_that_differ_make_a_claim_disputed() {
        assert_eq!(verdict(&[page("data", "supports"), page("data", "contradicts")]), "disputed");
        assert_eq!(verdict(&[page("data", "partly"), page("data", "supports")]), "partly");
        // A report against it changes nothing.
        assert_eq!(verdict(&[page("data", "supports"), page("report", "contradicts")]), "confirmed");
    }

    #[test]
    fn a_report_is_a_lead_and_comes_after_the_primary_sources() {
        let mut unproved = json!({"kind": "fact", "check": check("fact", vec![page("report", "supports"), page("report", "context")], "A report says so")});
        assert_eq!(leads(&unproved).len(), 1);
        unproved["kind"] = json!("prediction");
        assert!(leads(&unproved).is_empty());
        let proved = check("fact", vec![page("report", "supports"), page("data", "supports")], "");
        assert_eq!((&proved["verdict"], &proved["links"][0]["type"]), (&json!("confirmed"), &json!("data")));
        assert!(leads(&json!({"kind": "fact", "check": proved})).is_empty());
    }

    #[test]
    fn research_follows_the_check_and_then_the_video_itself() {
        assert_eq!(research(&[]), 50.0);
        assert_eq!(research(&[claim("fact", "none", "confirmed")]), 100.0);
        assert_eq!(research(&[claim("fact", "strong", "unverified")]), 75.0);
        assert_eq!(research(&[claim("fact", "strong", "confirmed"), claim("fact", "none", "unverified")]), 73.0);
        // Correct details do not help a video whose main claim is false.
        assert_eq!(research(&[claim("fact", "strong", "false"), claim("fact", "strong", "confirmed"), claim("fact", "strong", "confirmed")]), 25.0);
    }

    #[test]
    fn sources_count_by_how_close_they_are_to_the_origin() {
        let source = |kind: &str, origin: &str| json!({"type": kind, "origin": origin});
        let strong = [claim("fact", "strong", "unverified")];
        assert_eq!(sources(&strong, &[source("data", "")]), 90.0);
        assert_eq!(sources(&strong, &[source("report", "The customs office's table")]), 50.0);
        assert_eq!(sources(&strong, &[source("report", "")]), 20.0);
        assert_eq!(sources(&strong, &[source("rating", "")]), 15.0);
        assert_eq!(sources(&strong, &[]), 50.0);
        assert_eq!(sources(&[claim("fact", "partial", "unverified")], &[]), 20.0);
    }

    #[test]
    fn reasoning_needs_evidence_and_not_certainty() {
        let with = |mut claim: Value, more: Value| {
            for (name, value) in more.as_object().unwrap() {
                claim[name] = value.clone();
            }
            reasoning(&[claim])
        };
        assert_eq!(reasoning(&[]), 50.0);
        assert_eq!(reasoning(&[claim("fact", "none", "confirmed")]), 70.0);
        assert_eq!(reasoning(&[claim("fact", "strong", "false")]), 10.0);
        let open = || claim("analysis", "partial", "unverified");
        assert_eq!(with(open(), json!({})), 40.0);
        assert_eq!(with(open(), json!({"counter": "But others say", "answered": false})), 50.0);
        assert_eq!(with(open(), json!({"counter": "But others say", "answered": true})), 60.0);
        assert_eq!(with(open(), json!({"certain": "There is no doubt"})), 20.0);
        let coming = || claim("prediction", "strong", "unverified");
        assert_eq!(with(coming(), json!({})), 30.0);
        assert_eq!(with(coming(), json!({"counter": "It may not happen", "answered": true})), 85.0);
        assert_eq!(with(coming(), json!({"certain": "It will happen", "counter": "It may not happen", "answered": true})), 20.0);
    }

    #[test]
    fn a_quote_has_to_be_in_the_transcript() {
        let lines: Vec<Line> = vec![(0.0, 4.0, "Prices rose, but the".into()), (4.0, 4.0, "farmers disagree.".into()), (8.0, 4.0, "价格一定会上涨".into())];
        let mut claims = json!([
            {"counter": "but the [4] Farmers disagree", "answered": true, "certain": "一定会上涨"},
            {"counter": "the farmers all agree", "answered": true, "certain": "prices"},
        ]);
        prove_quotes(&mut claims, &lines);
        assert_eq!(claims[0], json!({"counter": "but the [4] Farmers disagree", "answered": true, "certain": ""}), "five characters are too few");
        assert_eq!(claims[1], json!({"counter": "", "answered": false, "certain": ""}));
        claims[0]["certain"] = json!("价格一定会上涨");
        prove_quotes(&mut claims, &lines);
        assert_eq!(claims[0]["certain"], "价格一定会上涨");
    }
}

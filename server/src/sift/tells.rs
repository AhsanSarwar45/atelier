//! Stock phrases that language models overuse in scripts. They are evidence
//! for the scoring model and not a verdict: people use some of them too, so
//! what matters is how densely they occur.

use std::sync::LazyLock;

use regex::Regex;

type Patterns = LazyLock<Vec<(&'static str, Regex)>>;

fn compiled(patterns: &[(&'static str, &str)]) -> Vec<(&'static str, Regex)> {
    patterns.iter().map(|(name, pattern)| (*name, Regex::new(pattern).expect("a valid pattern"))).collect()
}

static ENGLISH: Patterns = LazyLock::new(|| compiled(&[
    ("not X, but Y", r"(?i)\b(?:is|was|are|were|it'?s|this|that'?s)(?:n'?t| not)(?: just| only| merely| simply| about)?\b[^.?!]{3,70}[.,;—-]\s*(?:it'?s|it is|it was|but|they'?re|this is|that'?s)\b"),
    ("teaser line", r"(?i)\b(?:here'?s (?:the thing|where|what|why|the (?:part|twist|catch|problem|kicker))|but here'?s|and that'?s (?:where|when|exactly)|this is where (?:it|things)|let that sink in|and (?:it|this) changes everything|what (?:happened|came) next)\b"),
    ("inflated phrase", r"(?i)\b(?:a testament to|game[- ]chang\w+|paradigm shift|delve|tapestry|ever-(?:evolving|changing)|in the realm of|at the heart of|quietly (?:building|reshaping|becoming|changing)|the real story|rewrit(?:e|ing) the rules|fundamentally (?:chang|reshap|alter)\w+|uncomfortable truth)\b"),
    ("question then answer", r"(?i)\b(?:the (?:result|answer|reason|problem|catch|solution|irony|implication)|why|how so|so what)\?\s+[A-Z]"),
    ("no X, no Y", r"(?i)\bno \w+(?: \w+)?[,.] no \w+(?: \w+)?[,.]"),
]));

static CHINESE: Patterns = LazyLock::new(|| compiled(&[
    ("not X, but Y", "(?:不是|不仅仅是|不只是|并非)[^。？！]{2,40}(?:而是|更是)"),
    ("teaser line", "(?:更可怕的是|真正可怕的是|但真正的|更关键的是|更重要的是|值得注意的是|接下来的事情|事情并没有这么简单|你以为)"),
    ("inflated phrase", "(?:颠覆性|底层逻辑|降维打击|前所未有|标志着|重塑|赋能|里程碑)"),
    ("question then answer", "(?:为什么|原因是什么|结果呢|答案是什么)？"),
]));

/// How many there are in 1,000 words, and how often each occurs.
pub fn count(text: &str, language: &str) -> (f64, Vec<(&'static str, usize)>) {
    let chinese = language.starts_with("zh");
    let words = match chinese {
        true => text.chars().filter(|letter| ('\u{4e00}'..='\u{9fff}').contains(letter)).count() as f64 / 1.6,
        false => text.split_whitespace().count() as f64,
    };
    let patterns = if chinese { &CHINESE } else { &ENGLISH };
    let found: Vec<_> = patterns.iter().map(|(name, pattern)| (*name, pattern.find_iter(text).count())).filter(|(_, many)| *many > 0).collect();
    let total: usize = found.iter().map(|(_, many)| many).sum();
    ((10_000.0 * total as f64 / words.max(200.0)).round() / 10.0, found)
}

#[cfg(test)]
mod tests {
    #[test]
    fn stock_phrases_are_counted() {
        let (density, found) = super::count("It's not just a road, it's a promise. But here's the thing. The result? Nobody came.", "en");
        assert_eq!(found, [("not X, but Y", 1), ("teaser line", 1), ("question then answer", 1)]);
        assert_eq!(density, 15.0);
        assert_eq!(super::count("这不是一条路，而是一个里程碑。", "zh").1, [("not X, but Y", 1), ("inflated phrase", 1)]);
        assert_eq!(super::count("We walked to the shop and bought bread.", "en"), (0.0, Vec::new()));
    }
}

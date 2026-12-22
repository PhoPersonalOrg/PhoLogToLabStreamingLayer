//! PhoLog domain vocabulary post-decode corrections.

use regex::Regex;
use serde::{Deserialize, Serialize};

pub const DOMAIN_HOTWORDS: [&str; 5] = ["EEG", "AMPH", "1.0+", "0.5+", "log"];
pub const DOMAIN_INITIAL_PROMPT: &str =
    "Lab notes covering EEG, AMPH dosing at 1.0+ or 0.5+, and log entries.";

const CORRECTION_SPECS: &[(&str, &str)] = &[
    (r"(?i)\bone[\s-]+point[\s-]+(?:oh|o|zero)[\s-]+plus\b", "1.0+"),
    (r"(?i)\b1[\s-]*point[\s-]*(?:oh|o|zero)[\s-]*plus\b", "1.0+"),
    (r"(?i)\b1\s*\.\s*0\s*(?:plus|\+)\b", "1.0+"),
    (r"(?i)\b1\s*\.\s*0\+", "1.0+"),
    (r"(?i)\b(?:zero|oh|o)[\s-]+point[\s-]+five[\s-]+plus\b", "0.5+"),
    (r"(?i)\b0[\s-]*point[\s-]*five[\s-]*plus\b", "0.5+"),
    (r"(?i)\b0\s*\.\s*5\s*(?:plus|\+)\b", "0.5+"),
    (r"(?i)\b0\s*\.\s*5\+", "0.5+"),
    (r"(?i)\bE[\s.-]*E[\s.-]*G\.?\b", "EEG"),
    (r"(?i)\beegee\b", "EEG"),
    (r"(?i)\beeg\b", "EEG"),
    (r"(?i)\bA[\s.-]*M[\s.-]*P[\s.-]*H\.?\b", "AMPH"),
    (r"(?i)\bamph\b", "AMPH"),
    (r"(?i)\bamp\b", "AMPH"),
    (r"(?i)\bamf\b", "AMPH"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LiveWord {
    pub text: String,
    pub start: f64,
    pub end: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probability: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LiveEmission {
    pub text: String,
    pub start: f64,
    pub end: f64,
    pub absolute_start: String,
    pub absolute_end: String,
    pub words: Vec<LiveWord>,
}

pub fn get_hotwords() -> Vec<String> {
    DOMAIN_HOTWORDS.iter().map(|s| s.to_string()).collect()
}

pub fn get_initial_prompt() -> String {
    DOMAIN_INITIAL_PROMPT.to_string()
}

pub fn apply_domain_corrections(text: &str) -> String {
    if text.is_empty() {
        return text.to_string();
    }
    let mut out = text.to_string();
    for (pat, repl) in CORRECTION_SPECS {
        let re = Regex::new(pat).expect("domain regex");
        out = re.replace_all(&out, *repl).into_owned();
    }
    out
}

fn is_multiword_pattern(pat: &str) -> bool {
    pat.contains(r"[\s-") || pat.contains(r"\s") || pat.contains("[\\s.-]")
}

fn collapse_multiword_corrections(words: &mut Vec<LiveWord>) {
    if words.len() < 2 {
        return;
    }
    let multi: Vec<(&str, &str)> = CORRECTION_SPECS
        .iter()
        .copied()
        .filter(|(pat, _)| is_multiword_pattern(pat))
        .collect();
    if multi.is_empty() {
        return;
    }
    let mut i = 0;
    while i < words.len() {
        let mut collapsed = false;
        let max_n = 5.min(words.len() - i);
        for n in (2..=max_n).rev() {
            let joined = words[i..i + n]
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            for (pat, repl) in &multi {
                let re = Regex::new(pat).expect("domain regex");
                if re.is_match(joined.trim()) && re.find(joined.trim()).map(|m| m.as_str() == joined.trim()).unwrap_or(false)
                {
                    let mut new_word = words[i].clone();
                    new_word.text = (*repl).to_string();
                    new_word.end = words[i + n - 1].end;
                    words.splice(i..i + n, [new_word]);
                    collapsed = true;
                    break;
                }
            }
            if collapsed {
                break;
            }
        }
        if !collapsed {
            i += 1;
        }
    }
}

pub fn apply_domain_corrections_to_emission(mut emission: LiveEmission) -> LiveEmission {
    emission.text = apply_domain_corrections(&emission.text);
    for word in &mut emission.words {
        word.text = apply_domain_corrections(&word.text);
    }
    collapse_multiword_corrections(&mut emission.words);
    if !emission.words.is_empty() {
        emission.text = emission
            .words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .to_string();
    }
    emission
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrects_eeg_amph_and_doses() {
        assert_eq!(apply_domain_corrections("logged eeg and amph"), "logged EEG and AMPH");
        assert_eq!(apply_domain_corrections("one point oh plus"), "1.0+");
        assert_eq!(apply_domain_corrections("0.5 plus"), "0.5+");
        assert_eq!(apply_domain_corrections("keep log"), "keep log");
    }

    #[test]
    fn collapses_multiword_dose_span() {
        let emission = LiveEmission {
            text: "one point oh plus".into(),
            start: 0.0,
            end: 1.2,
            absolute_start: "t0".into(),
            absolute_end: "t1".into(),
            words: vec![
                LiveWord { text: "one".into(), start: 0.0, end: 0.3, probability: None },
                LiveWord { text: "point".into(), start: 0.3, end: 0.6, probability: None },
                LiveWord { text: "oh".into(), start: 0.6, end: 0.9, probability: None },
                LiveWord { text: "plus".into(), start: 0.9, end: 1.2, probability: None },
            ],
        };
        let out = apply_domain_corrections_to_emission(emission);
        assert_eq!(out.words.len(), 1);
        assert_eq!(out.words[0].text, "1.0+");
        assert_eq!(out.text, "1.0+");
        assert_eq!(out.words[0].end, 1.2);
    }
}

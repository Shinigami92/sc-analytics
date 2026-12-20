//! A small writer for the Prometheus text exposition format (version 0.0.4).
//!
//! Families are collected first and rendered at the end, so samples of one family are always
//! contiguous and its `# HELP` / `# TYPE` lines appear exactly once, whatever order the caller
//! adds samples in.

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// The content type of the text exposition format.
pub const CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Gauge,
    Counter,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Gauge => "gauge",
            Kind::Counter => "counter",
        }
    }
}

struct Family {
    help: &'static str,
    kind: Kind,
    samples: Vec<(String, f64)>,
}

/// Collects metric families and renders them in the text format.
#[derive(Default)]
pub struct Exposition {
    families: BTreeMap<&'static str, Family>,
}

impl Exposition {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a gauge sample.
    pub fn gauge(&mut self, name: &'static str, help: &'static str, labels: &[(&str, &str)], value: f64) {
        self.push(name, help, Kind::Gauge, labels, value);
    }

    /// Adds a gauge sample from a boolean (1 or 0).
    pub fn flag(&mut self, name: &'static str, help: &'static str, labels: &[(&str, &str)], value: bool) {
        self.gauge(name, help, labels, if value { 1.0 } else { 0.0 });
    }

    /// Adds a counter sample. `name` must end in `_total`.
    pub fn counter(&mut self, name: &'static str, help: &'static str, labels: &[(&str, &str)], value: f64) {
        debug_assert!(name.ends_with("_total"), "counter {name} must end in _total");
        self.push(name, help, Kind::Counter, labels, value);
    }

    /// Declares a family without adding a sample, so `# HELP` and `# TYPE` show even while the
    /// family has no series (for example a counter with a label nobody has used yet).
    pub fn declare(&mut self, name: &'static str, help: &'static str, kind: Kind) {
        self.families.entry(name).or_insert_with(|| Family {
            help,
            kind,
            samples: Vec::new(),
        });
    }

    fn push(&mut self, name: &'static str, help: &'static str, kind: Kind, labels: &[(&str, &str)], value: f64) {
        let family = self.families.entry(name).or_insert_with(|| Family {
            help,
            kind,
            samples: Vec::new(),
        });
        debug_assert_eq!(family.kind, kind, "metric {name} added with two types");
        family.samples.push((render_labels(labels), value));
    }

    /// Renders every family in name order.
    pub fn render(&self) -> String {
        let mut out = String::with_capacity(16 * 1024);
        for (name, family) in &self.families {
            let _ = writeln!(out, "# HELP {name} {}", escape_help(family.help));
            let _ = writeln!(out, "# TYPE {name} {}", family.kind.as_str());
            for (labels, value) in &family.samples {
                let _ = writeln!(out, "{name}{labels} {}", format_value(*value));
            }
        }
        out
    }
}

fn render_labels(labels: &[(&str, &str)]) -> String {
    if labels.is_empty() {
        return String::new();
    }
    let mut out = String::from("{");
    for (index, (key, value)) in labels.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(key);
        out.push_str("=\"");
        out.push_str(&escape_label_value(value));
        out.push('"');
    }
    out.push('}');
    out
}

fn escape_label_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_help(help: &str) -> String {
    help.replace('\\', "\\\\").replace('\n', "\\n")
}

fn format_value(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value.is_infinite() {
        if value > 0.0 {
            "+Inf".to_owned()
        } else {
            "-Inf".to_owned()
        }
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_samples_by_family_and_escapes_labels() {
        let mut exp = Exposition::new();
        exp.gauge("b_metric", "B help", &[("x", "1")], 1.0);
        exp.counter("a_total", "A help", &[], 3.0);
        exp.gauge("b_metric", "B help", &[("x", "say \"hi\"\\\n")], 2.5);
        exp.declare("c_total", "C help", Kind::Counter);

        let text = exp.render();
        assert_eq!(
            text,
            "# HELP a_total A help\n# TYPE a_total counter\na_total 3\n\
             # HELP b_metric B help\n# TYPE b_metric gauge\nb_metric{x=\"1\"} 1\n\
             b_metric{x=\"say \\\"hi\\\"\\\\\\n\"} 2.5\n\
             # HELP c_total C help\n# TYPE c_total counter\n"
        );
    }

    #[test]
    fn formats_special_values() {
        assert_eq!(format_value(f64::NAN), "NaN");
        assert_eq!(format_value(f64::INFINITY), "+Inf");
        assert_eq!(format_value(f64::NEG_INFINITY), "-Inf");
        assert_eq!(format_value(0.1), "0.1");
        assert_eq!(format_value(1e21), "1000000000000000000000");
    }
}

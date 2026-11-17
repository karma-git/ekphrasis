//! Jinja2-compatible rendering of the shared templates.

use minijinja::Environment;
use pc_core::store::Root;
use pc_core::{Error, Result};
use serde_json::{json, Map, Value};

pub struct Templates {
    env: Environment<'static>,
}

impl Templates {
    pub fn new(root: &Root) -> Self {
        let mut env = Environment::new();
        minijinja_contrib::add_to_environment(&mut env);
        // Match MarkupSafe's HTML entities exactly, including unescaped slashes.
        env.set_formatter(|out, state, value| {
            if state.auto_escape() == minijinja::AutoEscape::Html && !value.is_safe() {
                if let Some(text) = value.as_str() {
                    let mut escaped = String::new();
                    for ch in text.chars() {
                        match ch {
                            '&' => escaped.push_str("&amp;"),
                            '<' => escaped.push_str("&lt;"),
                            '>' => escaped.push_str("&gt;"),
                            '\'' => escaped.push_str("&#39;"),
                            '"' => escaped.push_str("&#34;"),
                            _ => escaped.push(ch),
                        }
                    }
                    return minijinja::escape_formatter(
                        out,
                        state,
                        &minijinja::Value::from_safe_string(escaped),
                    );
                }
            }
            minijinja::escape_formatter(out, state, value)
        });
        env.set_unknown_method_callback(|state, value, method, args| {
            if method == "rsplit" {
                if let Some(text) = value.as_str() {
                    let (separator, max): (String, Option<usize>) =
                        minijinja::value::from_args(args)?;
                    if separator.is_empty() {
                        return Err(minijinja::Error::new(
                            minijinja::ErrorKind::InvalidOperation,
                            "empty separator",
                        ));
                    }
                    let mut parts: Vec<_> = text
                        .rsplitn(max.map_or(usize::MAX, |n| n.saturating_add(1)), &separator)
                        .collect();
                    parts.reverse();
                    return Ok(minijinja::Value::from_serialize(parts));
                }
            }
            minijinja_contrib::pycompat::unknown_method_callback(state, value, method, args)
        });
        env.set_loader(minijinja::path_loader(root.templates()));
        let css_v = std::fs::metadata(root.static_dir().join("style.css"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        env.add_global("css_v", css_v);
        let presets: Map<String, Value> = root
            .presets()
            .into_iter()
            .map(|(k, v)| (k, json!(v)))
            .collect();
        env.add_global("presets", minijinja::Value::from_serialize(presets));
        let ranges: Map<String, Value> = pc_imaging::ops::ADJ_RANGES
            .iter()
            .map(|(key, lo, hi, label, unit)| {
                let number = |n: f64| {
                    if *key == "exposure" {
                        json!(n)
                    } else {
                        json!(n as i32)
                    }
                };
                (
                    (*key).into(),
                    json!([number(*lo), number(*hi), label, unit]),
                )
            })
            .collect();
        env.add_global("adj_ranges", minijinja::Value::from_serialize(ranges));
        Self { env }
    }

    pub fn render(&self, name: &str, context: &Value) -> Result<String> {
        self.env
            .get_template(name)
            .and_then(|template| template.render(context))
            .map_err(|e| Error::BadInput(format!("template {name}: {e:#}")))
    }
}

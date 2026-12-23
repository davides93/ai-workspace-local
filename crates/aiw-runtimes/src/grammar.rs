//! GBNF grammar compiler for [`ResponseFormat`] (`json_object` and `json_schema`).
//!
//! Produces llama.cpp-compatible GBNF grammars rooted at `root`, used by [`crate::embedded`]
//! to constrain token sampling at decode time.

use crate::types::ResponseFormat;
use serde_json::Value;

/// Base RFC 8259 JSON primitive rules shared by every generated grammar.
const JSON_PRIMITIVES: &str = r#"ws ::= [ \t\n\r]*
value ::= object | array | string | number | boolean | null
object ::= "{" ws ( string ":" ws value ("," ws string ":" ws value)* )? "}" ws
array ::= "[" ws ( value ("," ws value)* )? "]" ws
string ::= "\"" ( [^"\\\x7F\x00-\x1F] | "\\" (["\\/bfnrt] | "u" [0-9a-fA-F]{4}) )* "\"" ws
number ::= ("-"? ([0-9] | [1-9] [0-9]*)) ("." [0-9]+)? ([eE] [-+]? [0-9]+)? ws
integer ::= ("-"? ([0-9] | [1-9] [0-9]*)) ws
boolean ::= ("true" | "false") ws
null ::= "null" ws
"#;

/// Largest `minItems` the grammar spells out, one item after the other. Its error starts with `minItems`.
const MAX_MIN_ITEMS: u64 = 256;

/// Compiles `rf` into a llama.cpp GBNF grammar string with entry rule `root`.
///
/// Returns `Ok(None)` for [`ResponseFormat::Text`] (no grammar constraint needed).
pub fn response_format_to_gbnf(rf: &ResponseFormat) -> Result<Option<String>, String> {
    match rf {
        ResponseFormat::Text => Ok(None),
        ResponseFormat::JsonObject => Ok(Some(format!("root ::= ws object\n{JSON_PRIMITIVES}"))),
        ResponseFormat::JsonSchema { json_schema } => {
            rf.validate()?;
            let mut compiler = Compiler::default();
            let root_expr = compiler.compile(&json_schema.schema, "root")?;
            let mut out = format!("root ::= ws {root_expr}\n");
            for (name, body) in compiler.rules {
                out.push_str(&format!("{name} ::= {body}\n"));
            }
            out.push_str(JSON_PRIMITIVES);
            Ok(Some(out))
        }
    }
}

#[derive(Default)]
struct Compiler {
    rules: Vec<(String, String)>,
    seq: usize,
}

impl Compiler {
    fn next_rule(&mut self, prefix: &str) -> String {
        self.seq += 1;
        let clean: String = prefix.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
        let clean = clean.trim_matches('-');
        let tag = if clean.is_empty() { "node" } else { clean };
        format!("r-{tag}-{}", self.seq)
    }

    fn compile(&mut self, schema: &Value, hint: &str) -> Result<String, String> {
        let Some(obj) = schema.as_object() else {
            return Err("schema must be a JSON object".into());
        };
        if let Some(c) = obj.get("const") {
            return Ok(format!("{} ws", gbnf_literal(&c.to_string())));
        }
        if let Some(Value::Array(variants)) = obj.get("enum") {
            if variants.is_empty() {
                return Err("enum cannot be empty".into());
            }
            let alts: Vec<String> = variants.iter().map(|v| format!("{} ws", gbnf_literal(&v.to_string()))).collect();
            let rule = self.next_rule(hint);
            self.rules.push((rule.clone(), alts.join(" | ")));
            return Ok(rule);
        }
        if let Some(t) = obj.get("type") {
            let types: Vec<&str> = match t {
                Value::String(s) => vec![s.as_str()],
                Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
                _ => return Err("invalid `type` keyword".into()),
            };
            if types.is_empty() {
                return Err("empty `type` array".into());
            }
            if types.len() == 1 {
                return self.compile_typed(types[0], obj, hint);
            }
            let mut alts = Vec::with_capacity(types.len());
            for ty in types {
                alts.push(self.compile_typed(ty, obj, &format!("{hint}-{ty}"))?);
            }
            let rule = self.next_rule(hint);
            self.rules.push((rule.clone(), alts.join(" | ")));
            return Ok(rule);
        }
        if obj.contains_key("properties") || obj.contains_key("required") {
            return self.compile_object(obj, hint);
        }
        if obj.contains_key("items") {
            return self.compile_array(obj, hint);
        }
        Ok("value".into())
    }

    fn compile_typed(&mut self, ty: &str, obj: &serde_json::Map<String, Value>, hint: &str) -> Result<String, String> {
        match ty {
            "string" => Ok("string".into()),
            "number" => Ok("number".into()),
            "integer" => Ok("integer".into()),
            "boolean" => Ok("boolean".into()),
            "null" => Ok("null".into()),
            "object" => self.compile_object(obj, hint),
            "array" => self.compile_array(obj, hint),
            other => Err(format!("unsupported JSON Schema type `{other}`")),
        }
    }

    fn compile_object(&mut self, obj: &serde_json::Map<String, Value>, hint: &str) -> Result<String, String> {
        let Some(props) = obj.get("properties").and_then(Value::as_object) else {
            return Ok("object".into());
        };
        if props.is_empty() {
            if obj.get("additionalProperties") == Some(&Value::Bool(false)) {
                return Ok("\"{\" ws \"}\" ws".into());
            }
            return Ok("object".into());
        }
        let required: Vec<&str> =
            obj.get("required").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();

        // Keep deterministic property ordering: required keys first (in sorted order), then optional keys.
        let mut req_keys: Vec<&String> = Vec::new();
        let mut opt_keys: Vec<&String> = Vec::new();
        for k in props.keys() {
            if required.contains(&k.as_str()) {
                req_keys.push(k);
            } else {
                opt_keys.push(k);
            }
        }
        req_keys.sort();
        opt_keys.sort();

        let allow_extra = obj.get("additionalProperties") != Some(&Value::Bool(false));
        let mut ordered_keys: Vec<(&String, bool)> = Vec::with_capacity(props.len());
        for k in req_keys {
            ordered_keys.push((k, true));
        }
        for k in opt_keys {
            ordered_keys.push((k, false));
        }

        let mut kv_rules: Vec<(String, bool)> = Vec::with_capacity(ordered_keys.len());
        for (k, is_req) in ordered_keys {
            let val_rule = self.compile(&props[k], k)?;
            let kv_name = self.next_rule(&format!("{hint}-{k}-kv"));
            let key_lit = gbnf_literal(&serde_json::to_string(k).unwrap_or_else(|_| format!("\"{k}\"")));
            self.rules.push((kv_name.clone(), format!("{key_lit} ws \":\" ws {val_rule}")));
            kv_rules.push((kv_name, is_req));
        }

        let rule = self.next_rule(hint);
        let all_required = kv_rules.iter().all(|(_, req)| *req);
        let body = if all_required && !allow_extra {
            let seq = kv_rules.iter().map(|(r, _)| r.as_str()).collect::<Vec<_>>().join(" \",\" ws ");
            format!("\"{{\" ws {seq} \"}}\" ws")
        } else {
            // Build right-to-left chain for optional trailing fields and optional additionalProperties.
            let extra_kv = if allow_extra {
                let extra = self.next_rule(&format!("{hint}-extra-kv"));
                self.rules.push((extra.clone(), "string \":\" ws value".into()));
                Some(extra)
            } else {
                None
            };
            let mut req_parts = Vec::new();
            let mut opt_parts = Vec::new();
            for (r, is_req) in kv_rules {
                if is_req {
                    req_parts.push(r);
                } else {
                    opt_parts.push(r);
                }
            }
            if !req_parts.is_empty() {
                // Each tail is a rule of its own: it is used twice by the one before it, so inlining it
                // would double the grammar with every optional property.
                let mut tail = extra_kv.as_ref().map(|e| format!("(\",\" ws {e})*")).unwrap_or_default();
                for opt in opt_parts.into_iter().rev() {
                    let body = if tail.is_empty() { format!("(\",\" ws {opt})?") } else { format!("(\",\" ws {opt} {tail} | {tail})") };
                    tail = self.next_rule(&format!("{hint}-tail"));
                    self.rules.push((tail.clone(), body));
                }
                let req_seq = req_parts.join(" \",\" ws ");
                if tail.is_empty() {
                    format!("\"{{\" ws {req_seq} \"}}\" ws")
                } else {
                    format!("\"{{\" ws {req_seq} {tail} \"}}\" ws")
                }
            } else if let Some(extra) = extra_kv {
                // Only optional properties + additionalProperties allowed.
                format!("\"{{\" ws ( ( {extra} ) ( \",\" ws {extra} )* )? \"}}\" ws")
            } else {
                // Only optional properties, no additionalProperties: fallback to general object.
                "object".into()
            }
        };
        self.rules.push((rule.clone(), body));
        Ok(rule)
    }

    fn compile_array(&mut self, obj: &serde_json::Map<String, Value>, hint: &str) -> Result<String, String> {
        let min_items = obj.get("minItems").and_then(Value::as_u64).unwrap_or(0);
        if min_items > MAX_MIN_ITEMS {
            return Err(format!("minItems {min_items} is above the limit of {MAX_MIN_ITEMS}"));
        }
        let min_items = min_items as usize;
        let item_rule = match obj.get("items") {
            Some(item_schema) => self.compile(item_schema, &format!("{hint}-item"))?,
            None => "value".into(),
        };
        let max_items = obj.get("maxItems").and_then(Value::as_u64).map(|v| v as usize);
        let rule = self.next_rule(hint);
        let body = match (min_items, max_items) {
            (0, None) => format!("\"[\" ws ( {item_rule} (\",\" ws {item_rule})* )? \"]\" ws"),
            (min, None) => {
                let mut parts = vec![item_rule.clone()];
                for _ in 1..min {
                    parts.push(format!("\",\" ws {item_rule}"));
                }
                parts.push(format!("(\",\" ws {item_rule})*"));
                format!("\"[\" ws {} \"]\" ws", parts.join(" "))
            }
            (min, Some(max)) if max < min => return Err("maxItems cannot be smaller than minItems".into()),
            (0, Some(0)) => "\"[\" ws \"]\" ws".into(),
            (min, Some(max)) => {
                // Cap explicit unrolling to avoid huge grammars on very large maxItems.
                if max > 16 {
                    format!("\"[\" ws ( {item_rule} (\",\" ws {item_rule})* )? \"]\" ws")
                } else if min == 0 {
                    let mut chain = format!("(\",\" ws {item_rule})?").repeat(max.saturating_sub(1));
                    if !chain.is_empty() {
                        chain = format!(" {chain}");
                    }
                    format!("\"[\" ws ( {item_rule}{chain} )? \"]\" ws")
                } else {
                    let mut parts = vec![item_rule.clone()];
                    for _ in 1..min {
                        parts.push(format!("\",\" ws {item_rule}"));
                    }
                    for _ in min..max {
                        parts.push(format!("(\",\" ws {item_rule})?"));
                    }
                    format!("\"[\" ws {} \"]\" ws", parts.join(" "))
                }
            }
        };
        self.rules.push((rule.clone(), body));
        Ok(rule)
    }
}

/// Escapes a raw string into a GBNF double-quoted literal token.
fn gbnf_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::JsonSchemaFormat;
    use serde_json::json;

    #[test]
    fn text_response_format_produces_no_grammar() {
        assert_eq!(response_format_to_gbnf(&ResponseFormat::Text).unwrap(), None);
    }

    #[test]
    fn json_object_produces_object_root_grammar() {
        let g = response_format_to_gbnf(&ResponseFormat::JsonObject).unwrap().expect("grammar");
        assert!(g.starts_with("root ::= ws object\n"), "{g}");
        assert!(g.contains("object ::="));
        assert!(g.contains("string ::="));
    }

    #[test]
    fn json_schema_compiles_nested_object_array_and_enum() {
        let rf = ResponseFormat::JsonSchema {
            json_schema: JsonSchemaFormat {
                name: "pdf_summary".into(),
                description: None,
                strict: Some(true),
                schema: json!({
                    "type": "object",
                    "properties": {
                        "files": {
                            "type": "array",
                            "minItems": 1,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "name": { "type": "string" },
                                    "size_mb": { "type": "number" }
                                },
                                "required": ["name", "size_mb"],
                                "additionalProperties": false
                            }
                        },
                        "status": { "enum": ["ok", "error"] }
                    },
                    "required": ["files", "status"],
                    "additionalProperties": false
                }),
            },
        };
        let g = response_format_to_gbnf(&rf).unwrap().expect("grammar");
        assert!(g.starts_with("root ::= ws r-root-"), "{g}");
        assert!(g.contains("\\\"files\\\""));
        assert!(g.contains("\\\"size_mb\\\""));
        assert!(g.contains("\\\"ok\\\""));
        assert!(g.contains("\\\"error\\\""));
    }

    #[test]
    fn rejects_invalid_json_schema() {
        let rf = ResponseFormat::JsonSchema {
            json_schema: JsonSchemaFormat { name: "bad".into(), description: None, strict: None, schema: json!({"type": "not_a_type"}) },
        };
        assert!(response_format_to_gbnf(&rf).is_err());
    }

    fn compile(schema: Value) -> Result<String, String> {
        let rf = ResponseFormat::JsonSchema { json_schema: JsonSchemaFormat { name: "t".into(), description: None, strict: None, schema } };
        response_format_to_gbnf(&rf).map(|g| g.expect("grammar"))
    }

    fn object_with_optional(n: usize) -> Value {
        let props: serde_json::Map<String, Value> = (0..n).map(|i| (format!("p{i:02}"), json!({ "type": "string" }))).collect();
        json!({ "type": "object", "properties": props })
    }

    #[test]
    fn optional_properties_grow_the_grammar_linearly() {
        // Smallest first: a grammar that doubles per property fails at 8, long before 25 would take gigabytes.
        for n in [8, 12, 25, 50] {
            for closed in [false, true] {
                let mut schema = object_with_optional(n);
                schema["required"] = json!(["p00"]);
                if closed {
                    schema["additionalProperties"] = json!(false);
                }
                let len = compile(schema).unwrap().len();
                assert!(len < 1_000 + 200 * n, "{n} properties, closed {closed}: {len} bytes");
            }
        }
    }

    #[test]
    fn min_items_has_a_ceiling() {
        let items = |min: u64| json!({ "type": "array", "items": { "type": "string" }, "minItems": min });
        assert!(compile(items(256)).is_ok());
        for min in [257, 10_000] {
            let err = compile(items(min)).expect_err("too many required items");
            assert!(err.contains("minItems") && err.contains("256"), "{err}");
        }
    }
}

//! 設定（LSP 7.13）。`initializationOptions` と `workspace/didChangeConfiguration` で受け取る。
//! `{"kpc": {...}}` の形でも、`kpc` の中身だけでも受け付ける。知らない名前・型の違う値は無視する。

use crate::driver::Tools;
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub tools: Tools,
    /// 7.11 の型のヒント。
    pub type_hints: bool,
    /// 7.11 の型変換のヒント。
    pub coercion_hints: bool,
    /// `didChange` から解析を始めるまでの待ち時間。
    pub delay: Duration,
}

impl Settings {
    pub fn new(delay: Duration) -> Settings {
        Settings {
            tools: Tools {
                gxx: None,
                acl_dir: None,
                sanitize: true,
            },
            type_hints: true,
            coercion_hints: false,
            delay,
        }
    }

    /// `v` に書いてある項目だけを上書きする。
    pub fn apply(&mut self, v: &Value) {
        let v = v.get("kpc").unwrap_or(v);
        // `"kpc.gxx": ...` のような点で区切った名前も受け付ける
        let get = |path: &[&str]| -> Option<&Value> {
            let mut cur = v;
            for (i, p) in path.iter().enumerate() {
                if let Some(x) = cur.get(*p) {
                    cur = x;
                } else {
                    let rest = path[i..].join(".");
                    return cur
                        .get(&rest)
                        .or_else(|| v.get(format!("kpc.{}", path.join("."))));
                }
            }
            Some(cur)
        };
        let text = |x: &Value| {
            x.as_str()
                .map(|s| s.trim().to_string())
                .map(|s| (!s.is_empty()).then_some(s))
        };
        if let Some(s) = get(&["gxx"]).and_then(text) {
            self.tools.gxx = s;
        }
        if let Some(s) = get(&["aclDir"]).and_then(text) {
            self.tools.acl_dir = s;
        }
        if let Some(b) = get(&["sanitize"]).and_then(Value::as_bool) {
            self.tools.sanitize = b;
        }
        if let Some(b) = get(&["inlayHints", "types"]).and_then(Value::as_bool) {
            self.type_hints = b;
        }
        if let Some(b) = get(&["inlayHints", "coercions"]).and_then(Value::as_bool) {
            self.coercion_hints = b;
        }
        if let Some(n) = get(&["analysisDelayMs"]).and_then(Value::as_u64) {
            self.delay = Duration::from_millis(n.min(10_000));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_nested_and_dotted() {
        let mut s = Settings::new(Duration::from_millis(150));
        s.apply(&json!({"kpc": {"gxx": "g++-15", "sanitize": false, "inlayHints": {"coercions": true}}}));
        assert_eq!(s.tools.gxx.as_deref(), Some("g++-15"));
        assert!(!s.tools.sanitize);
        assert!(s.coercion_hints && s.type_hints);
        s.apply(&json!({"aclDir": "/opt/acl", "inlayHints.types": false, "analysisDelayMs": 50}));
        assert_eq!(s.tools.acl_dir.as_deref(), Some("/opt/acl"));
        assert!(!s.type_hints);
        assert_eq!(s.delay, Duration::from_millis(50));
        // 空文字は「設定なし」に戻す。型の違う値は無視する
        s.apply(&json!({"kpc.gxx": "", "sanitize": "no"}));
        assert_eq!(s.tools.gxx, None);
        assert!(!s.tools.sanitize);
    }
}

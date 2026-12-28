//! A page for when there is no connection. The browser keeps it, with a small script of
//! ours that shows it then, and that does nothing else.
#[cfg(test)]
const JOIN: &str = include_str!("join.js");
#[cfg(test)]
const PRINT: &str = include_str!("join.print");
const WORKER: &str = include_str!("worker.js");
/// Takes the script away again from browsers that still have it, once the site has no
/// such page any more.
const GONE: &str = "self.addEventListener(\"install\", () => self.skipWaiting());\nself.addEventListener(\"activate\", e => e.waitUntil((async () => {\n  for (const n of await caches.keys()) if (n.startsWith(\"op-\")) await caches.delete(n);\n  await registration.unregister();\n})()));\n";

/// The script that waits in the browser. `version` stands for this program.
pub(crate) fn worker(version: Option<&str>) -> String {
    version.map_or(GONE.into(), |v| format!("const PAGE = \"/offline\", NAME = \"op-{v}\";\n{WORKER}"))
}

#[cfg(test)]
#[test]
fn the_fingerprint_of_the_script() {
    use base64::prelude::*;
    use sha2::{Digest, Sha256};
    assert_eq!(PRINT.trim(), BASE64_STANDARD.encode(Sha256::digest(JOIN)), "write this into runtime/src/join.print");
    assert!(!JOIN.contains("</script") && !JOIN.contains("<!--") && !JOIN.contains('\r'));
}

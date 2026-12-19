//! What a server says about itself, read from its discovery document
//! (`https://DOMAIN/.well-known/hermod`), so people can tell what it is
//! before they sign up, and later from Help > About this server.
//!
//! Every app shows it the same way: as text, one labeled line each, never
//! the server's logo. [`lines`] gives the labels and values, and [`text`]
//! the whole as one piece, which the desktop app shows as one focusable
//! text a screen reader reads through.

use hermod_proto::SignupMode;
use hermod_proto::about::About;

use crate::engine::{Discovery, discover, printable};

/// One fact about a server: what it is, and its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoLine {
    pub label: &'static str,
    pub value: String,
}

/// The longest any one value shown, in characters. The server keeps its
/// own limits; this keeps a server that does not from flooding the screen.
const MOST: usize = 600;

fn clean(text: &str) -> String {
    let text = printable(text).replace('\n', " ");
    crate::history::cut(text.trim(), MOST).to_string()
}

/// How a sign-up mode reads.
pub fn signups(mode: SignupMode) -> &'static str {
    match mode {
        SignupMode::Closed => "Closed: ask the server's staff for an account or an invite",
        SignupMode::Approval => "Open, once the server's staff approve each request",
        SignupMode::Open => "Open to anyone",
    }
}

/// The facts in a discovery document, in the order the apps show them.
pub fn lines(doc: &Discovery) -> Vec<InfoLine> {
    let about: &About = &doc.about;
    let mut lines = Vec::new();
    let mut add = |label: &'static str, value: String| {
        if !value.is_empty() {
            lines.push(InfoLine { label, value });
        }
    };
    add("Server", clean(&doc.domain));
    add("Name", doc.name.as_deref().map(clean).unwrap_or_default());
    add(
        "Description",
        about.description.as_deref().map(clean).unwrap_or_default(),
    );
    add(
        "Sign-ups",
        doc.signups.map(signups).unwrap_or_default().to_string(),
    );
    add("Languages", clean(&about.language_names()));
    add(
        "Location",
        about.location.as_deref().map(clean).unwrap_or_default(),
    );
    add(
        "Contact email",
        about
            .contact
            .email
            .as_deref()
            .map(clean)
            .unwrap_or_default(),
    );
    add(
        "Contact account",
        about
            .contact
            .account
            .as_deref()
            .map(clean)
            .unwrap_or_default(),
    );
    add(
        "Reaching the staff",
        "Report a person, a message or a channel from the app: reports go to the server's staff."
            .into(),
    );
    if let Some(n) = &about.numbers {
        add(
            "Accounts",
            format!(
                "{} accounts, {} of them active in the last 30 days",
                n.accounts, n.active_month
            ),
        );
    }
    if let Some(blocked) = &about.blocked {
        add(
            "Blocked servers",
            if blocked.is_empty() {
                "none".into()
            } else {
                clean(
                    &blocked
                        .iter()
                        .map(|b| match &b.reason {
                            Some(r) => format!("{} ({r})", b.domain),
                            None => b.domain.clone(),
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                )
            },
        );
    }
    let pages = &about.pages;
    for (label, page) in [
        ("About page", &pages.about),
        ("What it can and cannot see", &pages.can_see),
        ("Terms of service", &pages.terms),
        ("Privacy policy", &pages.privacy_policy),
    ] {
        add(label, page.as_deref().map(clean).unwrap_or_default());
    }
    add(
        "Version",
        doc.server.as_deref().map(clean).unwrap_or_default(),
    );
    lines
}

/// The facts as text, one "Label: value" line each.
pub fn text(doc: &Discovery) -> String {
    lines(doc)
        .iter()
        .map(|l| format!("{}: {}", l.label, l.value))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The domain to ask: the part after @ of an address, or a domain.
pub fn domain_of(address: &str) -> Option<String> {
    let typed = address.trim();
    let domain = match hermod_proto::split_address(typed) {
        (_, Some(domain)) => domain,
        (name, None) => name,
    };
    let domain = domain.trim().trim_end_matches('/');
    (!domain.is_empty() && domain.contains('.') || domain == "localhost")
        .then(|| domain.to_ascii_lowercase())
}

/// Reads what the server for `address` (an address or a domain) says
/// about itself.
pub async fn fetch(address: &str) -> anyhow::Result<Discovery> {
    let Some(domain) = domain_of(address) else {
        anyhow::bail!("Type an address, such as kim@example.org, or a server's domain.");
    };
    discover(&domain)
        .await
        .map_err(|e| anyhow::anyhow!("Could not read what {domain} says about itself: {e:#}"))
}

/// As [`fetch`], for a thread that is not async: the terminal apps, and
/// the Android app's background calls.
pub fn fetch_blocking(address: &str) -> anyhow::Result<Discovery> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(fetch(address))
}

/// The lines a terminal shows for `address`: a heading, then the facts,
/// or why they could not be read.
pub fn terminal_lines(address: &str) -> Vec<String> {
    match fetch_blocking(address) {
        Ok(doc) => std::iter::once(format!("About {}:", clean(&doc.domain)))
            .chain(
                lines(&doc)
                    .into_iter()
                    .map(|l| format!("{}: {}", l.label, l.value)),
            )
            .collect(),
        Err(e) => vec![format!("{e:#}")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(json: serde_json::Value) -> Discovery {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_discovery_document_reads_as_labeled_lines() {
        let d = doc(serde_json::json!({
            "domain": "example.org",
            "websocket": "wss://hermod.example.org/ws",
            "protocol": 1,
            "server": "Hermod 0.1.0",
            "name": "Example Talk",
            "signups": "approval",
            "web_login": true,
            "description": "A server for the Kim family\nand friends.",
            "languages": ["en", "de"],
            "location": "Run from Germany",
            "contact": { "account": "kim@example.org" },
            "pages": { "about": "https://hermod.example.org/about" },
            "numbers": { "accounts": 12, "active_month": 5 },
        }));
        let lines = lines(&d);
        let get = |label: &str| {
            lines
                .iter()
                .find(|l| l.label == label)
                .map(|l| l.value.as_str())
        };
        assert_eq!(get("Name"), Some("Example Talk"));
        assert_eq!(
            get("Description"),
            Some("A server for the Kim family and friends.")
        );
        assert_eq!(get("Languages"), Some("English, German"));
        assert_eq!(get("Contact account"), Some("kim@example.org"));
        assert_eq!(get("Contact email"), None);
        assert_eq!(
            get("Accounts"),
            Some("12 accounts, 5 of them active in the last 30 days")
        );
        assert_eq!(get("Blocked servers"), None);
        assert_eq!(get("Version"), Some("Hermod 0.1.0"));
        assert!(get("Sign-ups").unwrap().contains("approve"));
        let all = text(&d);
        assert!(
            all.starts_with("Server: example.org\nName: Example Talk\n"),
            "{all}"
        );
    }

    #[test]
    fn a_bare_document_still_reads() {
        let d = doc(serde_json::json!({
            "domain": "example.net",
            "websocket": "wss://example.net/ws",
            "protocol": 1,
            "web_login": false,
        }));
        let lines = lines(&d);
        assert_eq!(lines[0].value, "example.net");
        assert!(lines.iter().all(|l| l.label != "Name"));
    }

    #[test]
    fn the_domain_comes_from_an_address_or_a_domain() {
        assert_eq!(domain_of("kim@Example.org").as_deref(), Some("example.org"));
        assert_eq!(domain_of("example.net").as_deref(), Some("example.net"));
        assert_eq!(domain_of("kim"), None);
        assert_eq!(domain_of("  "), None);
    }
}

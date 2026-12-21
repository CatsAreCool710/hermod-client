//! Finding emoji for a message or for a reaction.

use wxdragon::prelude::*;

/// Finds an emoji by name, such as thumbs or heart, and lets the user
/// choose one; an emoji typed in instead is taken as it is.
pub fn pick(parent: &dyn WxWidget) -> Option<String> {
    let ask = TextEntryDialog::builder(
        parent,
        "Find an emoji by name, such as thumbs, heart or smile. Or type the emoji itself:",
        "Emoji",
    )
    .build();
    crate::editing::prompt(&ask);
    if ask.show_modal() != ID_OK {
        return None;
    }
    let query = ask.get_value().unwrap_or_default().trim().to_string();
    if query.is_empty() {
        return None;
    }
    // Typed or pasted as it is: no letters to search for.
    if !query.chars().any(|c| c.is_ascii_alphanumeric()) {
        return Some(query);
    }
    let found = hermod_core::emoji::search(&query);
    if found.is_empty() {
        MessageDialog::builder(parent, &format!("No emoji is called {query}."), "Emoji")
            .with_style(MessageDialogStyle::OK)
            .build()
            .show_modal();
        return None;
    }
    let rows: Vec<String> = found
        .iter()
        .map(|e| hermod_core::emoji::described(e))
        .collect();
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    let choose =
        SingleChoiceDialog::builder(parent, &format!("Emoji for {query}:"), "Emoji", &refs).build();
    if choose.show_modal() != ID_OK {
        return None;
    }
    let i = usize::try_from(choose.get_selection()).ok()?;
    found.get(i).map(|e| e.as_str().to_string())
}

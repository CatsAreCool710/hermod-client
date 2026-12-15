//! New devices, told as they come. A device that is new on the account's
//! own signed device list is always said: "A new device was linked to
//! your account: Kim's phone, today at 18:02. If this was not you,
//! change your keys in Keys and devices." A verified contact's new device
//! is noted quietly in the conversation: "Sam linked a new device."
//!
//! Each device keeps the last list it saw of each account, in what it
//! keeps of people, so a device that was offline says it when it is back.
//! The notice comes from the list the account's identity key signs; only
//! the name and the time are the server's word, from its list of logins
//! (`key_device`), and serve as a label.

use std::collections::BTreeSet;

use hermod_proto::{ClientMessage, DeviceInfo, DeviceList, Target, same_address};

use super::{Mic, Out, Session, Speaker, account, unix_now};

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    /// The devices on `list` of `address`, as this device saw them last:
    /// kept, and the ones new since given back. None the first time this
    /// device sees the account's list: there is nothing to tell then.
    fn devices_seen(&mut self, address: &str, list: &DeviceList) -> Vec<String> {
        let now: BTreeSet<String> = list.devices.iter().map(|d| d.device.clone()).collect();
        let key = address.to_lowercase();
        let before = self.seen_devices.insert(key, now.clone());
        if before.as_ref() != Some(&now) {
            self.people_changed = true;
        }
        match before {
            Some(before) => now.difference(&before).cloned().collect(),
            None => Vec::new(),
        }
    }

    /// The account's own signed device list was taken: a device new on it
    /// since this device last saw it is said, once named by the server's
    /// list of logins.
    pub(super) fn own_list_seen(&mut self, list: &DeviceList) -> Vec<Out> {
        let me = self.keys.cert().map(|c| c.device);
        let address = self.address.clone();
        let new: Vec<String> = self
            .devices_seen(&address, list)
            .into_iter()
            .filter(|d| Some(d) != me.as_ref())
            .collect();
        if new.is_empty() {
            return Vec::new();
        }
        let asked = !self.new_own_devices.is_empty();
        self.new_own_devices.extend(new);
        if asked {
            return Vec::new();
        }
        vec![account(ClientMessage::ListDevices)]
    }

    /// The server's list of this account's logins came: the new devices
    /// waiting to be said are named by it.
    pub(super) fn name_new_devices(&mut self, logins: &[DeviceInfo]) {
        for device in std::mem::take(&mut self.new_own_devices) {
            let login = logins
                .iter()
                .find(|l| l.key_device.as_deref() == Some(device.as_str()));
            self.say(new_device_words(
                login.map(|l| (l.name.as_str(), l.created_at)),
            ));
        }
    }

    /// A contact's signed device list was taken: if they are verified, a
    /// device new on it is noted in your conversation with them, once,
    /// with no sound. An unverified contact's is kept all the same, so
    /// verifying them later tells nothing of devices from before.
    pub(super) fn contact_list_seen(&mut self, address: &str, list: &DeviceList) {
        let new = self.devices_seen(address, list);
        if new.is_empty() {
            return;
        }
        let Some(contact) = self
            .vault
            .contacts
            .iter()
            .find(|c| same_address(&self.contact_address(&c.name), address))
            .filter(|c| c.verified)
            .map(|c| c.name.clone())
        else {
            return;
        };
        let Some(id) = self
            .rooms
            .iter()
            .find(|(_, r)| r.conversation == Target::Contact(contact.clone()))
            .map(|(id, _)| id.clone())
        else {
            return;
        };
        let who = self.display(address);
        let at = unix_now() as i64;
        for device in new {
            let uid = format!("new device {} {device}", address.to_lowercase());
            self.keep_notice(&id, &uid, at, &format!("{who} linked a new device."));
        }
    }
}

/// What a new device of this account is said as: named by its login, with
/// when it logged in, if the server's list has it.
fn new_device_words(login: Option<(&str, i64)>) -> String {
    const IF_NOT_YOU: &str = "If this was not you, change your keys in Keys and devices.";
    match login {
        Some((name, at)) if !name.trim().is_empty() => format!(
            "A new device was linked to your account: {}, {}. {IF_NOT_YOU}",
            name.trim(),
            spoken_time(at)
        ),
        Some((_, at)) => format!(
            "A new device was linked to your account {}. {IF_NOT_YOU}",
            spoken_time(at)
        ),
        None => format!("A new device was linked to your account. {IF_NOT_YOU}"),
    }
}

/// When something happened, as it is said, in the user's time zone:
/// "today at 18:02", "yesterday at 18:02", or "on 10 December at 18:02",
/// with the year if it is another.
pub(crate) fn spoken_time(at: i64) -> String {
    let Ok(stamp) = jiff::Timestamp::from_second(at) else {
        return String::new();
    };
    let zone = jiff::tz::TimeZone::system();
    let then = stamp.to_zoned_datetime(zone.clone());
    let now = jiff::Timestamp::now().to_zoned_datetime(zone);
    let days = (now.date() - then.date()).get_days();
    let clock = then.strftime("%H:%M");
    match days {
        0 => format!("today at {clock}"),
        1 => format!("yesterday at {clock}"),
        _ if now.date().year() == then.date().year() => {
            format!("on {} at {clock}", then.strftime("%-d %B"))
        }
        _ => format!("on {} at {clock}", then.strftime("%-d %B %Y")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_device_is_said_with_its_name_and_when() {
        let now = jiff::Timestamp::now().as_second();
        let said = new_device_words(Some(("Kim's phone", now)));
        assert!(
            said.starts_with("A new device was linked to your account: Kim's phone, today at "),
            "{said}"
        );
        assert!(said.ends_with(". If this was not you, change your keys in Keys and devices."));
        let yesterday = now - 24 * 3600;
        assert!(spoken_time(yesterday).starts_with("yesterday at "));
        assert!(
            new_device_words(Some(("", now)))
                .starts_with("A new device was linked to your account today at ")
        );
        assert_eq!(
            new_device_words(None),
            "A new device was linked to your account. If this was not you, change your keys in Keys and devices."
        );
    }
}

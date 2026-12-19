//! Account operations that require a fresh review and a second user action.
//! Keep the previous secret until the exact home-signed receipt arrives.
use super::{
    AccountSecret, ClientMessage, Event, Mic, Out, Session, Speaker, Target, account, unix_now,
};
use anyhow::{Context, Result, ensure};
use hermod_proto::{
    binding::{Channel, Id},
    control::{
        AccountStanding, Assignment, rules_hash,
        settlement::*,
        transfer::{Carried, Current},
    },
    identity::{Continuation, Mode, Outcome, Renewal, Replace, Review, ReviewPage},
    record::{Digest, Signed},
    wire::{AccountRequest as Request, AccountResult as Answer},
};
use zeroize::Zeroizing;

const WAITING: &str = "pending identity change";

pub(super) fn ask(action: Request) -> Out {
    account(ClientMessage::AccountControl {
        action: Box::new(action),
    })
}

#[derive(Default)]
pub(super) struct Controls {
    notices: Vec<MemberNotice>,
    awaiting_host: std::collections::HashSet<String>,
    review: Option<(Id, Mode, Vec<ReviewPage>)>,
    after_save: Option<AfterSave>,
    identity: Option<Review>,
    pending: Option<Pending>,
    deleting: bool,
    plan: Option<Checklist>,
    number: Option<u32>,
    retiring: std::collections::HashMap<String, Retirement>,
    vacant: std::collections::HashMap<String, Id>,
    // Only remember a request for the local question. Never queue a
    // destructive command while the copy is still being checked.
    ask_when_checked: std::collections::HashSet<String>,
    pub(super) closed: std::collections::HashMap<u32, (String, Id)>,
}

struct Retirement {
    pending: hermod_proto::retirement::Pending,
    sent: std::time::Instant,
    again: bool,
    empty: bool,
    open: bool,
}

impl Controls {
    // Do not race an unbound public name against its historical answer.
    pub(super) fn defer_open(&mut self, id: &str) -> bool {
        if let Some(check) = self.retiring.get_mut(id).filter(|c| c.empty) {
            check.open = true;
            return true;
        }
        false
    }

    pub(super) fn bound(&mut self, id: &str) {
        self.vacant.remove(id);
        self.closed.retain(|_, (room, _)| room != id);
    }

    pub(super) fn forget_room(&mut self, id: &str) {
        self.bound(id);
        self.ask_when_checked.remove(id);
        self.retiring.remove(id);
    }
}

enum AfterSave {
    Review,
    Confirm(u32),
}

struct Checklist {
    plan: AccountDeletionPlan,
    challenge: Id,
    page: OwnedChannels,
    rows: Vec<OwnedChannel>,
    request: Option<Id>,
}

struct Pending {
    review: Review,
    secret: AccountSecret,
    stages: Vec<Continuation>,
    change: Replace,
    vault: Option<String>,
}

fn number() -> u32 {
    u32::from_le_bytes(Id::fresh().0[..4].try_into().unwrap())
}

impl Pending {
    fn next(&self) -> Out {
        ask(match self.stages.last() {
            Some(stage) => Request::StageIdentity {
                proof: Box::new(self.change.proof.clone()),
                continuation: Box::new(stage.clone()),
            },
            None => Request::ReplaceIdentity {
                change: Box::new(self.change.clone()),
            },
        })
    }

    // The device store is encrypted. Store only for final submission,
    // once every signed continuation has a matching staging reply.
    async fn send(&self, keys: &mut hermod_e2ee::Device) -> Result<Out> {
        if self.stages.is_empty() {
            let secret = Zeroizing::new(self.secret.to_bytes());
            let data = Zeroizing::new(serde_json::to_string(&(
                &self.review,
                &self.change,
                &*secret,
                &self.vault,
            ))?);
            keys.remember(WAITING, &data).await?;
        }
        Ok(self.next())
    }
}

impl<M: Mic, S: Speaker> Session<'_, M, S> {
    // A save can begin while the dialog is open. Resume only the
    // answer to that same review, with all its original checks.
    pub(super) async fn review_saved_lists(&mut self) -> Result<Vec<Out>> {
        if self.saving.is_some() || !self.edits.is_empty() {
            return Ok(Vec::new());
        }
        match self.controls.after_save.take() {
            Some(AfterSave::Review) => Ok(self.key_review(Mode::Linked)),
            Some(AfterSave::Confirm(n)) => self.confirm_account(n).await,
            None => Ok(Vec::new()),
        }
    }
    pub(super) fn key_review(&mut self, mode: Mode) -> Vec<Out> {
        self.controls.after_save = None;
        if self.controls.pending.is_some() {
            self.say("Waiting for the server to confirm your last key change.");
            return Vec::new();
        }
        if mode == Mode::Linked
            && (self.keys.secret().is_none() || !self.vault_loaded || self.vault_unread)
        {
            self.say(
                "Link this device and wait for your lists to finish saving before changing keys.",
            );
            return Vec::new();
        }
        if mode == Mode::Linked && self.saving.is_some() {
            self.controls.identity = None;
            self.controls.number = None;
            self.controls.review = None;
            self.controls.after_save = Some(AfterSave::Review);
            self.say("Waiting for your lists to finish saving before reviewing the key change.");
            return Vec::new();
        }
        if mode == Mode::StartOver && (self.link.is_none() || self.keys.secret().is_some()) {
            self.say("This device is linked already. Starting over is for a device that cannot be linked.");
            return Vec::new();
        }
        let operation = Id::fresh();
        self.controls.review = Some((operation, mode, Vec::new()));
        self.controls.identity = None;
        self.controls.number = None;
        vec![ask(Request::ReviewIdentity {
            operation,
            mode,
            cursor: None,
        })]
    }

    fn room_for(&mut self, channel: &Channel) -> Option<String> {
        self.rooms
            .keys()
            .find(|id| {
                self.keys
                    .checkpoint(id)
                    .ok()
                    .flatten()
                    .is_some_and(|p| p.base().channel == channel)
            })
            .cloned()
    }

    fn prompt(&mut self, question: String) {
        let number = number();
        self.controls.number = Some(number);
        self.emit(Event::AccountReview { number, question });
    }

    fn got_review(&mut self, page: ReviewPage) -> Result<Vec<Out>> {
        let (operation, mode, mut pages) =
            self.controls.review.take().context("no pending review")?;
        let cursor = page.next();
        pages.push(page);
        if cursor.is_some() {
            self.controls.review = Some((operation, mode, pages));
            return Ok(vec![ask(Request::ReviewIdentity {
                operation,
                mode,
                cursor,
            })]);
        }
        let review = Review::assemble(pages).context("different pages")?;
        ensure!(
            review.mode == mode
                && review.operation == operation
                && review.account.address == self.address
                && review.account.at_home(&self.domain)
                && self
                    .identity
                    .as_ref()
                    .is_some_and(|i| i.identity_key == review.account.identity)
                && review.version >= self.own_list_version(),
            "identity changed"
        );
        let mut text = if mode == Mode::Linked {
            String::from(
                "Change your keys and log out every other device? You keep your lists. Contacts need a fresh agreement.",
            )
        } else {
            String::from(
                "Starting over loses your saved lists and unlinks your other devices. Try linking or using your recovery words first. Start over?",
            )
        };
        for (i, effect) in review.holdings.iter().enumerate() {
            let name = self
                .room_for(&effect.authority.channel)
                .map(|id| self.room_name(&id))
                .unwrap_or_else(|| format!("Channel {}", i + 1));
            let action = match &effect.outcome {
                Outcome::Continue => "you stay Owner".into(),
                Outcome::Delete => "deleted for everyone".into(),
                Outcome::Pass { successor, .. } => format!("passes to {}", successor.address),
                Outcome::LeaveCoowners => "the other Owners keep it".into(),
            };
            text.push_str(&format!(" {name} will be affected ({action})."));
        }
        self.controls.identity = Some(review);
        self.prompt(text);
        Ok(Vec::new())
    }

    fn prepare_identity(&mut self, review: Review) -> Result<Pending> {
        let secret = AccountSecret::generate();
        let identity = secret.identity_info();
        let certificate = secret.certify(&self.address, self.keys.id(), &self.keys.device_key());
        let first = secret.sign_device_list(
            &self.address,
            review.version.checked_add(1).context("version exhausted")?,
            vec![hermod_proto::keys::DeviceEntry {
                device: certificate.device.clone(),
                key: certificate.key.clone(),
            }],
        );
        let old = self.keys.secret().cloned();
        let proof = secret
            .confirm_identity(&review, &first, old.as_ref())
            .context("different account")?;
        let mut stages = Vec::new();
        let vault = if review.mode == Mode::Linked {
            let old = old.context("no previous signing key")?;
            ensure!(
                self.vault_loaded && !self.vault_unread && self.saving.is_none(),
                "wait for lists"
            );
            for effect in &review.holdings {
                let head = &effect.authority;
                let id = self
                    .room_for(&head.channel)
                    .context("open the owned channel")?;
                let pin = self
                    .keys
                    .checkpoint(&id)?
                    .context("unverified membership")?;
                ensure!(
                    self.authority(&pin.base()).as_ref() == Some(head),
                    "different head"
                );
                let info = self.rooms[&id].channel.as_ref().context("no staff list")?;
                let admins = self.channel_admins(&self.room_name(&id));
                let assignment = Assignment {
                    owner: review.account.clone(),
                    holding: effect.holding,
                };
                let current = Current {
                    authority: head,
                    room: &id,
                    roster: info.signed.rosters.last().context("missing roster")?,
                    policy: info.signed.policy.as_ref(),
                    effective: &admins,
                    assignment: &assignment,
                };
                let mut next = admins.clone();
                next.iter_mut()
                    .find(|a| a.key == review.account.identity && a.address == self.address)
                    .context("not the Owner")?
                    .key = secret.identity_key();
                let roster = info.next.as_ref().context("unknown roster")?.roster(next);
                let rules = info.rules.clone().map(|mut p| {
                    p.roster = roster.index;
                    secret.sign_policy(&p)
                });
                let next = Carried {
                    roster: old.sign_roster(&roster),
                    rules,
                };
                let approval = old
                    .renew_ownership(&Renewal {
                        consent: proof.consent.digest(),
                        holding: effect.holding,
                        authority: head.clone(),
                        roster: Digest(next.roster.hash()),
                        rules: next.rules.as_ref().map(rules_hash),
                    })
                    .context("cannot renew")?;
                let stage = Continuation { approval, next };
                ensure!(
                    current.renews(&proof, review.operation, &stage),
                    "ownership changed"
                );
                stages.push(stage);
            }
            // The address book survives. A contact agreement binds the
            // previous identity and is never consent for its successor.
            let mut retained = self.vault.clone();
            for c in &mut retained.contacts {
                c.ended = true;
            }
            Some(hermod_proto::to_b64(
                &secret.seal_vault(&Zeroizing::new(serde_json::to_vec(&retained)?)),
            ))
        } else {
            None
        };
        let change = Replace {
            identity,
            certificate,
            first,
            proof,
        };
        ensure!(
            change.confirms(&review, self.keys.id()),
            "different replacement"
        );
        Ok(Pending {
            review,
            secret,
            stages,
            change,
            vault,
        })
    }

    pub(super) async fn recover_change(
        &mut self,
        published: Option<&hermod_proto::IdentityInfo>,
    ) -> Result<Option<Out>> {
        let Some(raw) = self
            .keys
            .recall(WAITING)
            .await?
            .map(Zeroizing::new)
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        let (review, change, bytes, vault): (Review, Replace, [u8; 32], Option<String>) =
            serde_json::from_str(&raw)?;
        let secret = AccountSecret::from_bytes(*Zeroizing::new(bytes));
        ensure!(
            change.identity == secret.identity_info()
                && change.confirms(&review, self.keys.id())
                && review.account.address == self.address,
            "wrong pending identity"
        );
        let request = ask(Request::IdentityReceipt {
            operation: review.operation,
            consent: change.proof.consent.digest(),
        });
        if published == Some(&change.identity) {
            self.controls.pending = Some(Pending {
                review,
                secret,
                stages: Vec::new(),
                change,
                vault,
            });
            self.say("Checking the result of your last key change.");
            return Ok(Some(request));
        }
        if published.is_some_and(|p| p.identity_key == review.account.identity) {
            // A lost submission is never retried with a different key.
            self.controls.pending = Some(Pending {
                review,
                secret,
                stages: Vec::new(),
                change,
                vault,
            });
            self.say(
                "Your last key change is unconfirmed. Check the result before starting another.",
            );
            return Ok(Some(request));
        }
        Ok(None)
    }

    async fn retired_identity(&mut self, event: Signed<AccountStanding>) -> Result<Vec<Out>> {
        let pending = self
            .controls
            .pending
            .as_ref()
            .context("no pending identity")?;
        let receipt = self
            .server_keys
            .iter()
            .find_map(|k| {
                event.open(&k.key).filter(|s| {
                    k.origin(&self.domain)
                        .issued(&s.issuer, super::groups::now())
                })
            })
            .context("wrong home key")?;
        let expected = pending
            .review
            .change(&pending.change.identity, &pending.change.first)
            .context("bad local change")?;
        ensure!(
            receipt.account == pending.review.account
                && receipt.event == pending.review.operation
                && receipt.retirement().as_ref() == Some(&expected)
                && pending.stages.is_empty(),
            "unrelated change"
        );
        let Pending {
            review,
            change,
            secret,
            vault,
            ..
        } = self.controls.pending.take().unwrap();
        self.keys
            .remember("vault", vault.as_deref().unwrap_or_default())
            .await?;
        self.keys.set_secret(secret).await?;
        self.keys.remember(WAITING, "").await?;
        self.link = None;
        self.identity = Some(change.identity.clone());
        self.devices = vec![change.certificate];
        self.list_sent = Some(review.version + 1);
        self.own_list = Some(change.first.clone());
        let mut out = Vec::new();
        if review.mode == Mode::StartOver {
            self.emit(Event::Linked);
            out.extend(self.own_log_starts_over());
            self.say("Started over with new keys. Your other devices need linking again, and your lists start empty.");
        } else {
            self.keys_changed = true;
            for c in &mut self.vault.contacts {
                c.ended = true;
            }
            self.say("Your keys changed. Link your other devices again. Check your contacts before sharing anything new.");
        }
        out.extend(self.made_identity(&change.identity));
        out.extend(self.made_list(&change.first));
        let ids: Vec<_> = self.rooms.keys().cloned().collect();
        for id in ids {
            self.keys.forget(&id);
            self.room_gone(&id);
            self.rooms.remove(&id);
            self.join_notes.remove(&id);
            self.join_accepts.remove(&id);
            self.handoff_wanted.remove(&id);
        }
        out.extend(self.device_ready());
        out.extend(self.set_up_recovery());
        Ok(out)
    }

    pub(super) fn deletion_review(&mut self) -> Vec<Out> {
        if self.keys.secret().is_none() || self.controls.pending.is_some() {
            self.say(
                "Link this device and finish any key change before reviewing account deletion.",
            );
            return Vec::new();
        }
        self.controls.after_save = None;
        self.controls.deleting = true;
        self.controls.number = None;
        self.controls.identity = None;
        self.controls.review = None;
        vec![ask(Request::DeletionPlan {
            request: Id::fresh(),
        })]
    }

    pub(super) fn cancel_account(&mut self) -> Vec<Out> {
        self.controls.after_save = None;
        self.controls.identity = None;
        self.controls.review = None;
        self.controls.deleting = false;
        self.controls.number = None;
        self.controls
            .plan
            .take()
            .map(|plan| {
                ask(Request::CancelDeletion {
                    plan: plan.plan.plan,
                })
            })
            .into_iter()
            .collect()
    }

    pub(super) async fn confirm_account(&mut self, number: u32) -> Result<Vec<Out>> {
        if self.controls.number != Some(number) {
            self.say("That review is no longer current. Review the change again.");
            return Ok(Vec::new());
        }
        if let Some(review) = &self.controls.identity
            && review.mode == Mode::Linked
        {
            if review.version < self.own_list_version() {
                self.cancel_account();
                self.say("Your device list changed. Review the key change again. No keys changed.");
                return Ok(Vec::new());
            }
            if self.saving.is_some() {
                self.controls.after_save = Some(AfterSave::Confirm(number));
                self.say("Waiting for your lists to finish saving before changing keys.");
                return Ok(Vec::new());
            }
        }
        self.controls.number = None;
        if let Some(review) = self.controls.identity.take() {
            let Ok(pending) = self.prepare_identity(review) else {
                self.say("Check every owned channel on this device before changing keys. No keys changed.");
                return Ok(Vec::new());
            };
            let message = pending.send(&mut self.keys).await?;
            self.controls.pending = Some(pending);
            return Ok(vec![message]);
        }
        if let Some(c) = &mut self.controls.plan
            && let Some(secret) = self.keys.secret()
        {
            let body = DeleteAccount {
                reviewed: c.plan.clone(),
                request: Id::fresh(),
                challenge: c.challenge,
                confirmed: true,
            };
            if let Some(confirmation) = secret.confirm_deletion(&body)
                && confirmation.confirmed(&c.plan, c.challenge, &c.rows) == Some(body.request)
            {
                c.request = Some(body.request);
                return Ok(vec![ask(Request::DeleteAccount { confirmation })]);
            }
        }
        self.say("Your account was not deleted. Review your channels first.");
        Ok(Vec::new())
    }

    fn owned(&mut self, page: OwnedPage) -> Result<Vec<Out>> {
        let c = self.controls.plan.as_mut().context("missing checklist")?;
        ensure!(c.plan.total == page.total, "different total");
        let next = page
            .next(&c.page, &self.domain)
            .map_err(anyhow::Error::msg)?;
        c.rows.extend(page.rows);
        if let Some(page) = next {
            c.page = page.clone();
            return Ok(vec![ask(Request::OwnedChannels { page })]);
        }
        let plan = &c.plan;
        ensure!(
            AccountDeletionPlan::from_index(
                plan.account.clone(),
                plan.plan,
                plan.revision,
                plan.reconciled,
                &c.rows
            )
            .as_ref()
                == Some(plan),
            "different assignments"
        );
        let mut clear = plan.reconciled;
        let rows = c.rows.clone();
        for (i, r) in rows.iter().enumerate() {
            let name = self
                .room_for(&r.channel)
                .map(|id| self.room_name(&id))
                .or_else(|| r.public_name.clone())
                .unwrap_or_else(|| format!("Private channel {}", i + 1));
            let text = match r.state {
                AssignmentState::Settled { .. } => continue,
                AssignmentState::AwaitingConsent => "waiting for acceptance",
                AssignmentState::Pending => "waiting for the server to finish",
                AssignmentState::Active if r.other_owners.is_empty() => {
                    "hand over the channel or delete it"
                }
                AssignmentState::Active => "leave it to the other Owners",
                _ => "ownership still needs checking",
            };
            self.say(format!("{name} — {text}."));
            clear = false;
        }
        if clear {
            self.prompt(
                "Delete your account for good? You will lose access on every device.".into(),
            );
        } else {
            self.say("Your account has not been deleted. Finish the checklist and review it again, or cancel deletion.");
        }
        Ok(Vec::new())
    }

    async fn answer(&mut self, answer: Answer) -> Result<Vec<Out>> {
        let mut out = Vec::new();
        match answer {
            Answer::IdentityReview { page } => return self.got_review(*page),
            Answer::IdentityStaged { approval } => {
                let pending = self.controls.pending.as_mut().context("no staged change")?;
                ensure!(
                    pending
                        .stages
                        .last()
                        .is_some_and(|s| s.approval.digest() == approval),
                    "wrong approval"
                );
                pending.stages.pop();
                out.push(pending.send(&mut self.keys).await?);
            }
            Answer::IdentityRetired { event } => return self.retired_identity(event).await,
            Answer::DeletionPlan { plan, challenge } => {
                ensure!(
                    self.controls.deleting
                        && plan.account.address == self.address
                        && plan.account.at_home(&self.domain)
                        && self
                            .keys
                            .secret()
                            .is_some_and(|s| s.identity_key() == plan.account.identity),
                    "wrong account"
                );
                self.controls.deleting = false;
                let page = OwnedChannels {
                    plan: plan.plan,
                    snapshot: plan.snapshot,
                    offset: 0,
                };
                self.controls.plan = Some(Checklist {
                    plan,
                    challenge,
                    page: page.clone(),
                    rows: Vec::new(),
                    request: None,
                });
                out.push(ask(Request::OwnedChannels { page }));
            }
            Answer::OwnedPage { page } => return self.owned(page),
            Answer::DeletionResult { decision } => match decision {
                DeletionResult::Deleted { request, .. }
                    if self
                        .controls
                        .plan
                        .as_ref()
                        .is_some_and(|p| p.request == Some(request)) =>
                {
                    self.end = Some("Your account was deleted.".into());
                    self.say("Your account was deleted.");
                }
                DeletionResult::Canceled { .. } => self.say("Account deletion canceled."),
                DeletionResult::Pending { .. } => {
                    self.say("Deletion is waiting for your owned channels to be settled.")
                }
                _ => anyhow::bail!("unexpected deletion answer"),
            },
            Answer::Offer { change } => self.owner_offered(change),
            Answer::Change { notice } if !self.vault_loaded || self.vault_unread => {
                // Login can deliver notices before the encrypted lists.
                // Excess deliveries stay unacknowledged at the server.
                if self.controls.notices.len() < 256
                    && !self
                        .controls
                        .notices
                        .iter()
                        .any(|n| n.id == notice.id && n.revision == notice.revision)
                {
                    self.controls.notices.push(notice);
                }
            }
            Answer::Change { notice } => out.extend(self.member_notice(notice)?),
            Answer::Retirement { answer } => out.extend(self.retirement_answer(answer)?),
            Answer::Receipt { .. } => {}
        }
        Ok(out)
    }

    pub(super) async fn account_answer(&mut self, answer: Answer) -> Vec<Out> {
        match self.answer(answer).await {
            Ok(out) => out,
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "an account update was not verified");
                self.say("Could not verify the account update. Waiting for a matching answer.");
                Vec::new()
            }
        }
    }

    pub(super) fn after_lists(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        if self.vault_loaded && !self.vault_unread {
            for n in std::mem::take(&mut self.controls.notices) {
                if let Ok(messages) = self.member_notice(n.clone()) {
                    out.extend(messages)
                } else {
                    self.controls.notices.push(n)
                }
            }
        }
        out
    }

    pub(super) fn saved_endings(&mut self, saved: usize) -> Vec<Out> {
        let mut out = Vec::new();
        self.kept.contact_edits.retain(|notice, (revision, index)| {
            if *index > saved {
                *index -= saved;
                return true;
            }
            out.push(ask(Request::Acknowledge {
                notice: *notice,
                revision: *revision,
            }));
            false
        });
        out
    }

    // Closure can arrive before the first admission, including when
    // confirmation was lost. Match the original invitation in the sealed
    // vault. A name or a cached directory entry is never enough.
    fn contact_ended(
        &mut self,
        n: &MemberNotice,
        proof: &hermod_proto::contact::End,
    ) -> Result<Vec<Out>> {
        if self.kept.contact_edits.contains_key(&n.id) {
            return Ok(Vec::new());
        }
        let me = self
            .keys
            .secret()
            .context("missing identity")?
            .identity_key();
        let found = self.vault.contacts.iter().find_map(|c| {
            let invitation = c.offer.as_ref()?;
            let key = hermod_proto::from_b64(&c.key)?;
            let pair = invitation.open(&me).or_else(|| invitation.open(&key))?;
            let room = c.room_key()?.id();
            (pair.channel == n.channel && pair.room == room).then_some((c, pair, invitation, room))
        });
        let Some((c, pair, invitation, id)) = found else {
            ensure!(
                self.vault_loaded && !self.vault_unread,
                "waiting for saved conversations"
            );
            return Ok(vec![ask(Request::Acknowledge {
                notice: n.id,
                revision: n.revision,
            })]);
        };
        let own = [&pair.inviter, &pair.recipient]
            .into_iter()
            .find(|a| a.identity.as_slice() == me && a.address == self.address)
            .context("other recipient")?;
        let other = pair.other(own).context("wrong conversation")?;
        let domain = super::domain_of(&other.address).context("missing peer home")?;
        let host = &pair.channel.host;
        let hubs = self.keys_of(host).context("unknown host")?;
        let homes = self.keys_of(&domain).context("unknown home")?;
        ensure!(
            other.address == self.contact_address(&c.name)
                && hubs.iter().any(|h| homes.iter().any(|k| {
                    proof.verified(
                        &hermod_proto::contact::ExpectedEnd {
                            pair: &pair,
                            invitation,
                            recipient: own,
                            hub: &h.origin(host),
                            home: &k.origin(&domain),
                            notice: n.id,
                        },
                        unix_now() as i64,
                    )
                })),
            "unverified contact closure"
        );
        if c.ended {
            return Ok(vec![ask(Request::Acknowledge {
                notice: n.id,
                revision: n.revision,
            })]);
        }
        let name = c.name.clone();
        let signed = invitation.clone();
        let mut out = self.pause_speech(&id);
        self.keys.hold_output(&id);
        if let Some(r) = self.rooms.get_mut(&id) {
            r.clean = false;
            r.closed = true;
            r.opened = false;
            r.fetching = false;
            *r.group = Default::default();
        }
        self.keys.forget(&id);
        self.keys.drop_history_keys(&id);
        self.kept
            .contact_edits
            .insert(n.id, (n.revision, self.edits.len() + 1));
        out.extend(self.edit(move |v| {
            if let Some(c) = v
                .contacts
                .iter_mut()
                .find(|c| c.offer.as_ref() == Some(&signed))
            {
                c.ended = true;
            }
        }));
        self.say(format!("The conversation with {name} has ended. Your history is still here. Add them again to send a new contact request."));
        out.extend(self.lookup(&other.address, true));
        Ok(out)
    }

    fn member_notice(&mut self, n: MemberNotice) -> Result<Vec<Out>> {
        if let ChannelNotice::ContactEnded { proof } = &n.change {
            return self.contact_ended(&n, proof);
        }
        let mut out = Vec::new();
        // A lapse can arrive in the same transaction as our Remove,
        // before its acceptance. Unsettled drafts cannot serve as pins.
        // Use our own signed draft only to name this notification.
        let settled = self.room_for(&n.channel);
        let id = settled.or_else(|| {
            if !matches!(
                &n.change,
                ChannelNotice::SuccessorLapsed { .. }
                    | ChannelNotice::HandoverLapsed { .. }
                    | ChannelNotice::PromotionLapsed { .. }
            ) {
                return None;
            }
            self.rooms.keys().find_map(|id| {
                let draft = self.keys.draft(id).ok()??;
                let head = draft.head().open(&draft.actor().device_key)?;
                (head.channel == n.channel && head.attempt.group.room == *id).then(|| id.clone())
            })
        });
        if let Some(id) = id {
            let name = self.room_name(&id);
            match n.change {
                ChannelNotice::ChannelEnded { generation } => {
                    if self
                        .keys
                        .checkpoint(&id)?
                        .is_some_and(|p| p.base().at.group.generation == generation)
                    {
                        out.extend(self.check_end(&id));
                    }
                }
                ChannelNotice::SuccessorLapsed { .. } => self.say(format!(
                    "Your successor for {name} is no longer eligible. Choose a new successor."
                )),
                ChannelNotice::HandoverLapsed { .. } => self.say(format!(
                    "The handover for {name} lapsed. Make a new offer to hand it over."
                )),
                ChannelNotice::PromotionLapsed { .. } => {
                    self.say(format!("The offer to become an Owner of {name} lapsed."))
                }
                ChannelNotice::ChannelChanged {
                    joins_locked,
                    suspended,
                    reason,
                    ..
                } => {
                    if suspended {
                        self.keys.hold_output(&id);
                        if let Some(room) = self.rooms.get_mut(&id) {
                            room.clean = false;
                        }
                        self.say(format!("{name} is suspended."));
                    } else if joins_locked {
                        self.say(format!("New joins to {name} are locked."));
                    } else if reason == MemberReason::Resumed {
                        self.say(format!("{name} is available again."));
                    }
                    out.extend(self.open_room(&id));
                }
                ChannelNotice::ContactEnded { .. } => unreachable!("checked by invitation"),
            }
        }
        out.push(ask(Request::Acknowledge {
            notice: n.id,
            revision: n.revision,
        }));
        Ok(out)
    }
}

use hermod_e2ee::retirement::Action;
impl<M: Mic, S: Speaker> Session<'_, M, S> {
    // A remote state or retirement answer needs a trusted signing
    // key before it can even be routed. Bootstrap through an ordinary
    // logged directory lookup of the pinned local Owner. Never use an
    // address or key extracted from an unchecked group announcement.
    pub(super) fn need_host(&mut self, id: &str) -> Option<Vec<Out>> {
        let r = self.rooms.get(id)?;
        let host = r.hub.as_deref()?;
        let Target::Channel(name) = &r.conversation else {
            return None;
        };
        if self
            .keys_of(host)
            .is_some_and(|list| list.iter().any(|k| k.valid_at(super::groups::now())))
        {
            self.controls.awaiting_host.remove(id);
            return None;
        }
        let contact = self.channel_admins(name).into_iter().find(|a| {
            a.level == hermod_proto::moderation::Level::Owner
                && hermod_proto::split_address(&a.address).1 == Some(host)
        });
        self.controls.awaiting_host.insert(id.to_string());
        Some(
            contact
                .and_then(|a| self.lookup(&a.address, false))
                .into_iter()
                .collect(),
        )
    }

    pub(super) fn hosts_available(&mut self) -> Vec<Out> {
        let ids: Vec<_> = self.controls.awaiting_host.iter().cloned().collect();
        let mut out = Vec::new();
        for id in ids {
            if !self.rooms.contains_key(&id) {
                self.controls.awaiting_host.remove(&id);
                continue;
            }
            if let Some(more) = self.need_host(&id) {
                out.extend(more);
                continue;
            }
            out.extend(self.check_end(&id));
            out.extend(self.fetch(&id));
        }
        out
    }

    fn empty_name(&mut self, id: &str) -> bool {
        // A pin saved by another device is still checked on join. It
        // does not make this device an old member.
        !self.private_room(id) && matches!(self.history.has_room_items(id), Ok(false))
    }

    pub(super) fn check_end(&mut self, id: &str) -> Vec<Out> {
        if self.challenge.is_none() {
            // Ready checks every room once the session is authenticated.
            return Vec::new();
        }
        if let Some(check) = self.controls.retiring.get_mut(id)
            && check.sent.elapsed() < std::time::Duration::from_secs(30)
        {
            // Closed and ChannelEnded can describe the same deletion.
            // Preserve the outstanding challenge. If its answer predates
            // the notice, get one fresh answer after it.
            check.again = true;
            return Vec::new();
        }
        if let Some(wait) = self.need_host(id) {
            return wait;
        }
        if !self
            .rooms
            .get(id)
            .is_some_and(|room| matches!(room.conversation, Target::Channel(_)))
        {
            return Vec::new();
        }
        let empty = self.empty_name(id);
        let room = &self.rooms[id];
        let host = room.hub.as_ref().unwrap_or(&self.domain);
        let probe = if empty {
            self.keys.check_empty_name(host, &room.key)
        } else {
            Ok(None)
        };
        let (pending, query, empty) = match probe {
            Ok(Some((p, q))) => (p, q, true),
            Ok(None) => match self.keys.retirement_state(id) {
                Ok(Action::Keep) => match self.keys.check_retirement(host, &room.key) {
                    Ok((p, q)) => (p, q, false),
                    Err(e) => {
                        tracing::warn!(error = %e, "could not check channel retirement");
                        return Vec::new();
                    }
                },
                Ok(state) => return self.apply_end(id, state),
                Err(e) => {
                    tracing::warn!(error = %e, "could not read the channel copy");
                    return Vec::new();
                }
            },
            Err(e) => {
                tracing::warn!(error = %e, "could not check the public name");
                return Vec::new();
            }
        };
        self.controls.retiring.insert(
            id.into(),
            Retirement {
                pending,
                sent: std::time::Instant::now(),
                again: false,
                empty,
                open: false,
            },
        );
        vec![ask(Request::CheckRetirement { query })]
    }

    fn retirement_answer(
        &mut self,
        signed: Signed<hermod_proto::retirement::Answer>,
    ) -> Result<Vec<Out>> {
        let (id, keys) = self
            .controls
            .retiring
            .iter()
            .find_map(|(id, check)| {
                let pending = &check.pending;
                let keys = self.keys_of(&pending.request().host)?;
                keys.iter()
                    .any(|k| {
                        signed
                            .open(&k.key)
                            .is_some_and(|a| a.check == *pending.request())
                    })
                    .then(|| (id.clone(), keys.to_vec()))
            })
            .context("other retirement")?;
        let check = self.controls.retiring.remove(&id).unwrap();
        let now = unix_now() as i64;
        let action = if check.empty && self.empty_name(&id) {
            let room = self.rooms.get(&id).context("no longer listed")?;
            self.keys
                .settle_empty_name(&room.key, check.pending, &signed, &keys, now)?
        } else {
            self.keys
                .settle_retirement(check.pending, &signed, &keys, now)?
        }
        .context("stale retirement")?;
        if let Action::Vacant(token) = action {
            self.controls.vacant.insert(id.clone(), token);
        }
        if action == Action::Keep && check.again {
            let mut out = self.check_end(&id);
            if check.open {
                out.extend(self.open_room(&id));
            }
            return Ok(out);
        }
        if self.controls.ask_when_checked.remove(&id)
            && matches!(action, Action::Vacant(_) | Action::Closed(_))
        {
            self.offer_closed_copy(&id, &self.room_name(&id));
        }
        if check.open && matches!(action, Action::Keep | Action::Vacant(_)) {
            return Ok(self.open_room(&id).into_iter().collect());
        }
        if action == Action::Keep
            && self
                .rooms
                .get(&id)
                .is_some_and(|r| r.group.closed_notice && !r.opened && !r.closed)
            && !self.keys.is_waiting(&id)
            && (self.keys.checkpoint(&id)?.is_some() || self.vault.group_heads.contains_key(&id))
            && let Some(r) = self.rooms.get_mut(&id)
        {
            let ask = r.group.start(&mut self.keys, &r.key, r.hub.clone())?;
            r.group.closed_notice = true;
            return Ok(vec![ask]);
        }
        Ok(self.apply_end(&id, action))
    }

    /// An explicit Delete or Leave can bring back the local question.
    /// Never turn a missing challenge alone into evidence of deletion.
    pub(super) fn offer_closed_copy(&mut self, id: &str, name: &str) -> bool {
        let token = match self.keys.retirement_state(id) {
            Ok(Action::Closed(token)) => token,
            Ok(Action::Keep)
                if self.controls.vacant.contains_key(id)
                    && !self.vault.group_heads.contains_key(id)
                    && !self.vault.room_floors.contains_key(id)
                    && self.empty_name(id)
                    && matches!(self.keys.checkpoint(id), Ok(None)) =>
            {
                self.controls.vacant[id]
            }
            Ok(Action::Keep)
                if (self.challenge.is_none()
                    || self
                        .controls
                        .retiring
                        .get(id)
                        .is_some_and(|check| check.empty))
                    && self.empty_name(id) =>
            {
                self.controls.ask_when_checked.insert(id.into());
                self.say(format!("Checking whether this device still has a copy of {name}. If it does, try again when it connects."));
                return true;
            }
            _ => return false,
        };
        let n = number();
        self.controls.closed.retain(|_, (room, _)| room != id);
        self.controls.closed.insert(n, (id.into(), token));
        let question = format!(
            "This device has no live copy of {name} to sign a deletion. Remove this entry and its local history from your list? This won't delete a new channel of that name."
        );
        self.emit(Event::EraseCopy {
            number: n,
            question,
        });
        true
    }

    pub(super) fn confirm_erasure(&mut self, n: u32) -> Vec<Out> {
        if let Some((id, token)) = self.controls.closed.remove(&n) {
            let action = if self.controls.vacant.get(&id) == Some(&token)
                && self.empty_name(&id)
                && !self.vault.group_heads.contains_key(&id)
                && !self.vault.room_floors.contains_key(&id)
            {
                self.keys.dismiss_empty_name(&id, token)
            } else {
                self.keys.confirm_retirement(&id, token)
            };
            if let Ok(Some(state)) = action {
                return self.apply_end(&id, state);
            }
        }
        self.say("That copy is no longer waiting for confirmation.");
        Vec::new()
    }

    pub(super) fn retirements_saved(&mut self, saved: usize) -> Vec<Out> {
        let mut retry = false;
        let before = self.kept.retire_edits.len();
        self.kept.retire_edits.retain(|room, (token, index)| {
            *index = index.saturating_sub(saved);
            if *index > 0 {
                return true;
            }
            match self.keys.finish_retirement(room, *token) {
                Ok(_) => false,
                Err(_) => {
                    retry = true;
                    true
                }
            }
        });
        if retry {
            self.say("This device will finish clearing the old copy on reconnect.");
        }
        if self.kept.retire_edits.len() < before {
            // A new list entry may already have arrived under the same name.
            return self.sync_rooms();
        }
        Vec::new()
    }

    fn apply_end(&mut self, id: &str, state: Action) -> Vec<Out> {
        if matches!(state, Action::Keep | Action::Vacant(_)) {
            return Vec::new();
        }
        self.keys.hold_output(id);
        let Some(r) = self.rooms.get_mut(id) else {
            return Vec::new();
        };
        r.closed = true;
        r.clean = false;
        let Target::Channel(name) = r.conversation.clone() else {
            return Vec::new();
        };
        match state {
            Action::Ask(token) => {
                let n = number();
                self.controls.closed.insert(n, (id.into(), token));
                let question = format!(
                    "This old copy of {name} is closed. This device could not match the deletion to it. Erase only this copy?"
                );
                self.emit(Event::EraseCopy {
                    number: n,
                    question,
                });
            }
            Action::Cleanup(token) => {
                let pin = self.vault.group_heads.get(id).cloned();
                let replacement = match pin
                    .as_ref()
                    .map(|p| p.covered_by_cleanup(&mut self.keys, id, token))
                    .transpose()
                {
                    Ok(Some(false)) => true,
                    Ok(_) => false,
                    Err(e) => {
                        tracing::warn!(error = %e, "could not compare channel lifetimes");
                        return Vec::new();
                    }
                };
                let local = self.controls.vacant.contains_key(id);
                self.forget_history(id);
                self.forget_away(id);
                self.room_gone(id);
                self.rooms.remove(id);
                if replacement {
                    // Another device already saved a new creation. The
                    // local cleanup has nothing to change in the vault.
                    if matches!(self.keys.finish_retirement(id, token), Ok(true)) {
                        return self.sync_rooms();
                    }
                    self.say("This device will finish clearing the old copy on reconnect.");
                    return Vec::new();
                }
                let room = id.to_string();
                if local {
                    self.say(format!("Removed {name} from your list."));
                } else {
                    self.say(format!("{name} was deleted."));
                }
                let key = hermod_proto::channel_key(&name);
                let prior = self.vault.channel_rosters.get(&key).cloned();
                let secret = self.vault.private_channels.get(&key).cloned();
                self.kept
                    .retire_edits
                    .insert(id.into(), (token, self.edits.len() + 1));
                let mut out = self.edit(move |v| {
                    // A vault conflict can reapply this edit to another
                    // device's later, same-named channel. Never erase it.
                    if v.channel_rosters.get(&key) == prior.as_ref()
                        && v.group_heads.get(&room) == pin.as_ref()
                        && v.private_channels.get(&key) == secret.as_ref()
                    {
                        super::channels::forget_channel(v, &name, &room);
                    }
                });
                out.push(account(ClientMessage::ChannelLimits));
                return out;
            }
            _ => {}
        }
        Vec::new()
    }
}

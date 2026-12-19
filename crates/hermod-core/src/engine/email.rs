//! Pre-login mail runs on short connections. No open session or account
//! keys are needed while a person reads rules or looks for a code.
use super::*;
use hermod_proto::email::{Event as Reply, Kind, Pending, Policy, Request};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EmailPrompt {
    Rules(String),
    Address,
    Code(String),
    Second,
    NewPassword,
    ConfirmPassword,
}
impl EmailPrompt {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Rules(_) => "I agree to the server's rules",
            Self::Address => "Email address",
            Self::Code(_) => "Enter the code we emailed to you",
            Self::Second => "Authenticator code or backup code",
            Self::NewPassword => "New password",
            Self::ConfirmPassword => "Confirm password",
        }
    }
}

pub fn notice(pending: &Pending) -> String {
    let what = match pending.kind {
        Kind::Reset => "Someone asked to reset your password by email.",
        Kind::Closure => "Someone asked to delete your account on the web.",
    };
    let when = pending
        .applies_at
        .map(|at| format!(" It takes effect at {}.", crate::history::when_full(at)))
        .unwrap_or_default();
    format!("{what}{when} You can stop it in Account > Security.")
}

pub fn describe(event: &Reply) -> String {
    match event {
        Reply::Rules { rules, .. } => format!("Updated server rules\n{}", readable(rules)),
        Reply::Status { status } => {
            let mut text = status
                .verified_at
                .map(|at| format!("Email verified on {}.", crate::history::when_full(at)))
                .unwrap_or_else(|| "No verified email address.".into());
            for p in &status.pending {
                text.push(' ');
                text.push_str(&notice(p));
            }
            text
        }
        Reply::Changed {
            verified_at: Some(_),
        } => "Your email address was verified.".into(),
        Reply::Changed { verified_at: None } => "Your email address was removed.".into(),
        Reply::ChangeCode => "Enter the code we emailed to you.".into(),
        Reply::Sent => "Test email sent.".into(),
        Reply::Notice { pending } => notice(pending),
        Reply::Problem { message } => one_line(message, MAX_SERVER_TEXT),
        Reply::Policy { policy } => format!(
            "Email configured: {}. Verification required: {}. Password reset: {}. Wait: {} seconds. Accounts per address: {}. Server rules: {}",
            policy.ready,
            policy.require,
            policy.password_reset,
            policy.wait_seconds,
            policy.accounts_per_address,
            readable(&policy.rules)
        ),
        _ => String::new(),
    }
}

fn readable(text: &str) -> String {
    text.lines()
        .map(|s| one_line(s, hermod_proto::email::MAX_RULES_BYTES))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) struct Flow<'a> {
    pub url: &'a str,
    pub commands: &'a mut UnboundedReceiver<Command>,
    pub events: &'a mut (dyn FnMut(Event) + Send),
}

const FAILED: &str = "Could not complete email verification. Try again.";
impl Flow<'_> {
    async fn ask(&mut self, prompt: EmailPrompt) -> Result<Hidden, String> {
        (self.events)(Event::EmailPrompt(prompt));
        loop {
            match self.commands.recv().await {
                Some(Command::EmailAnswer(answer)) => return Ok(answer),
                None | Some(Command::Quit) => return Err(LOGIN_CANCELLED.into()),
                _ => {}
            }
        }
    }

    async fn request(&mut self, msg: Request) -> Result<Reply, String> {
        let url = self.url.to_owned();
        let send = async move {
            let mut link = transport::connect(&url, None).await.ok()?;
            send_on(
                &mut link,
                Frame::Text(
                    ClientMessage::Email {
                        protocol: PROTOCOL_VERSION,
                        request: msg,
                    }
                    .to_json(),
                ),
            )
            .await
            .ok()?;
            let Frame::Text(t) = link.recv().await?.ok()? else {
                return None;
            };
            let ServerMessage::Email { event } = ServerMessage::from_json(&t).ok()? else {
                return None;
            };
            Some(event)
        };
        match tokio::time::timeout(Duration::from_secs(20), send)
            .await
            .ok()
            .flatten()
        {
            Some(Reply::Problem { message }) => Err(one_line(&message, MAX_SERVER_TEXT)),
            Some(reply) => Ok(reply),
            None => Err(FAILED.into()),
        }
    }

    pub(super) async fn policy(&mut self) -> Result<Policy, String> {
        let Reply::Policy { policy } = self.request(Request::Policy).await? else {
            return Err(FAILED.into());
        };
        Ok(policy)
    }

    pub(super) async fn signup(&mut self) -> Result<(Option<String>, Option<u64>), String> {
        let policy = self.policy().await?;
        let rules = policy.agreement();
        if rules.is_some()
            && self
                .ask(EmailPrompt::Rules(readable(&policy.rules)))
                .await?
                .expose()
                != "agree"
        {
            return Err(LOGIN_CANCELLED.into());
        }
        let address = if policy.require {
            Some(self.ask(EmailPrompt::Address).await?.expose().trim().into())
        } else {
            None
        };
        Ok((address, rules))
    }

    pub(super) async fn verify(
        &mut self,
        name: &str,
        address: &str,
        reset: bool,
    ) -> Result<Reply, String> {
        let mut detail = if reset {
            "If that address belongs to the account, a code is on its way."
        } else {
            "The six-digit code expires in 15 minutes."
        }
        .to_string();
        loop {
            let answer = self.ask(EmailPrompt::Code(detail)).await?;
            let code = answer.expose().trim().to_string();
            let username = name.to_owned();
            let email = address.to_owned();
            let message = match (reset, code.is_empty()) {
                (true, true) => Request::Reset { username, email },
                (true, false) => Request::CheckReset { username, code },
                (false, true) => Request::ResendSignup { username, email },
                (false, false) => Request::VerifySignup { username, code },
            };
            detail = match self.request(message).await {
                Ok(Reply::ResetRequested | Reply::SignupCode { .. }) => {
                    "Check your email for a new code.".into()
                }
                Ok(result) => return Ok(result),
                Err(reason) => reason,
            }
        }
    }

    pub(super) async fn reset(&mut self, address: &str) -> Result<String, String> {
        if !self.policy().await?.password_reset {
            return Err("Password reset by email is off on this server.".into());
        }
        let name = address.split('@').next().unwrap_or_default();
        let email = self.ask(EmailPrompt::Address).await?;
        let email = email.expose().trim();
        self.request(Request::Reset {
            username: name.to_owned(),
            email: email.into(),
        })
        .await?;
        let Reply::ResetVerified { ticket, second } = self.verify(name, email, true).await? else {
            return Err(FAILED.into());
        };
        let second = if second {
            Some(self.ask(EmailPrompt::Second).await?.expose().trim().into())
        } else {
            None
        };
        let password = loop {
            let first = self.ask(EmailPrompt::NewPassword).await?;
            if let Err(problem) = hermod_opaque::check_new_password(first.expose()) {
                (self.events)(Event::Say(problem.to_string()));
            } else if self.ask(EmailPrompt::ConfirmPassword).await?.expose() == first.expose() {
                break first;
            } else {
                (self.events)(Event::Say("The passwords did not match.".into()));
            }
        };
        let (setup, request) =
            hermod_opaque::register_start(password.expose()).map_err(opaque_problem)?;
        let Reply::PasswordChallenge { step, response } = self
            .request(Request::StartPassword {
                ticket,
                second,
                request,
            })
            .await?
        else {
            return Err(FAILED.into());
        };
        let record =
            tokio::task::spawn_blocking(move || setup.finish(password.expose(), &response))
                .await
                .map_err(|_| FAILED.to_string())?
                .map_err(opaque_problem)?;
        let Reply::PasswordScheduled { applies_at } = self
            .request(Request::FinishPassword { step, record })
            .await?
        else {
            return Err(FAILED.into());
        };
        Ok(format!(
            "Unless stopped, your new password works at {}. A logged-in device can approve it now. To recover messages you still need a linked device or recovery words.",
            crate::history::when_full(applies_at)
        ))
    }
}

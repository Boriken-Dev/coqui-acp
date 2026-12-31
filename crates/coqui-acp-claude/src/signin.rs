//! Signing in to Claude Code and renewing a login, by its own commands, through the host's spawner.
//!
//! `claude auth login` prints the page to open and waits for the code the page shows; a key or token is only checked
//! with `claude auth status`, which asks no model. A code, a key or a token goes to the command on its standard input
//! or in its environment, and is in no argument, answer, error or log.

use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::time::Duration;
use std::ffi::OsString;
use std::sync::mpsc;
use std::time::Instant;

use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::guatiao::{Status, Wipe};
use coqui_acp_api::{
    AUTH, Credentials, LoginForm, LoginMethodInfo, LoginOutcome, LoginPrompter, LoginRequest,
    OpenUrl, ProcessSpawner, RenewReport, RenewRequest,
};
use coqui_acp_harness::ThroughSpawner;
use coqui_acp_harness::account::{Accounts, Files, SecretText, rfc3339_ms};
use coqui_acp_harness::cli::{Cli, Next, address_in, host_of, plain, run};
use coqui_acp_harness::login::{Job, asked, reason, supervise};
use coqui_acp_harness::process::Launch;
use coqui_acp_harness::provider::{settings_as, track};
use serde_json::Value;

use crate::accounts::{
    self, CONSOLE, CONSOLE_METHOD, CREDENTIALS_FILE, FILE_KEY, LOGIN, LONG_LIVED_TOKEN,
    SUBSCRIPTION, VARIABLES, WebInputs,
};

/// How long, in milliseconds, `claude auth login` may take to finish after the pasted code is sent.
pub(crate) const LOGIN_FINISH_TIMEOUT_MS: u64 = 120_000;

/// How many times a pasted code is asked and sent when Claude Code refuses the line on standard error.
pub(crate) const MAX_CODE_ATTEMPTS: usize = 3;

/// How many questions one sign-in asks in all, answers `web` turned back itself included, so the form cannot repeat
/// without end.
const MAX_ASKS: usize = 2 * MAX_CODE_ATTEMPTS;

/// What the code form says about which code it wants, shown with every ask.
const CODE_HELP: &str = "The code is long and has a # in the middle. A short number that Claude emails you is entered on the claude.ai page, not here.";

/// What a pasted answer without a `#` most likely is, as a sentence for the form; Claude Code never sees it.
fn not_the_code(answer: &str) -> String {
    let digits =
        (4..=8).contains(&answer.len()) && answer.bytes().all(|byte| byte.is_ascii_digit());
    if digits {
        "That is the verification code Claude emailed you. Enter it on the claude.ai page, then paste the long code the page shows after you authorize.".to_string()
    } else {
        "That is not the whole code. Copy all of it, including the # in the middle: the page's own copy button takes the whole code, pressing on the text may take a part.".to_string()
    }
}

/// The fewest characters before the `#` that are taken for the whole authorization code; a shorter piece is asked again.
const CODE_LEAST: usize = 32;

/// The value of `name` in the query of `address`.
fn parameter<'a>(address: &'a str, name: &str) -> Option<&'a str> {
    let (_, query) = address.split_once('?')?;
    query
        .split(['&', '#'])
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        .filter(|value| !value.is_empty())
}

/// `answer` as the `code#state` Claude Code reads. The address the browser ended on is taken for the code in it, and a
/// state that was not copied is the one in `page`, the address Claude Code printed: only where that address has a code
/// challenge, which ties the code to this sign-in without the state.
fn completed(answer: &str, page: &str) -> String {
    let (code, state) = if answer.contains("://") {
        match parameter(answer, "code").filter(|code| code.len() >= CODE_LEAST) {
            Some(code) => (code, parameter(answer, "state").unwrap_or_default()),
            None => return answer.to_string(),
        }
    } else {
        answer.split_once('#').unwrap_or((answer, ""))
    };
    let expected = parameter(page, "code_challenge").and_then(|_| parameter(page, "state"));
    match expected {
        Some(expected)
            if code.len() >= CODE_LEAST && code != expected && expected.starts_with(state) =>
        {
            format!("{code}#{expected}")
        }
        _ if state.is_empty() => answer.to_string(),
        _ => format!("{code}#{state}"),
    }
}

/// How long after a line on standard error `web` waits to confirm the command did not exit before re-asking.
const STDERR_SETTLE: Duration = Duration::from_millis(50);

/// How close to its end a login must be for `claude auth status` to refresh it, in milliseconds (Claude Code's own
/// window).
pub(crate) const REFRESH_WINDOW_MS: i64 = 300_000;

/// The most output of a command that is kept, in bytes.
const OUTPUT: usize = 1 << 16;

fn failure(status: Status, why: &str) -> ProviderError {
    ProviderError::new(status, why)
}

/// A command line of Claude Code for the account commands: every credential variable removed, then `set`.
pub(crate) fn command(executable: &OsString, args: &[&str], set: &[(String, String)]) -> Launch {
    let mut launch = Launch::new(executable.clone()).args(args.iter().copied());
    launch.remove_env = VARIABLES.iter().map(OsString::from).collect();
    for (name, value) in set {
        launch = launch.env(name, value);
    }
    launch
}

/// What `claude auth status` says: whether it ran and was logged in, and the address of the person when it names one.
#[derive(Debug, Default)]
pub(crate) struct Checked {
    pub exited_ok: bool,
    pub logged_in: bool,
    pub label: Option<String>,
}

/// Runs `claude auth status` as `set` says, within `limit`; inside a sign-in, as part of its `job`, so that cancelling
/// ends it.
pub(crate) fn status(
    spawn: &ThroughSpawner,
    executable: &OsString,
    set: &[(String, String)],
    limit: Duration,
    job: Option<&Job>,
) -> Result<Checked, ProviderError> {
    let launch = command(executable, &["auth", "status"], set);
    let done = match job {
        Some(job) => job.run(spawn, &launch, None, limit, OUTPUT)?,
        None => run(spawn, &launch, None, limit, OUTPUT)
            .map_err(|_| ProviderError::internal("Claude Code could not be started"))?,
    };
    if done.timed_out {
        return Err(ProviderError::internal(
            "Claude Code did not answer `auth status` in time",
        ));
    }
    let text = String::from_utf8_lossy(&done.stdout).into_owned();
    let json: Option<Value> = serde_json::from_str(&text).ok();
    let logged_in = json
        .as_ref()
        .and_then(|j| j.get("loggedIn"))
        .and_then(Value::as_bool)
        .unwrap_or(done.succeeded());
    let label = json
        .as_ref()
        .and_then(|j| j.get("email"))
        .and_then(Value::as_str)
        .filter(|email| {
            !email.is_empty() && email.len() <= 254 && !email.chars().any(char::is_control)
        })
        .map(str::to_string);
    Ok(Checked {
        exited_ok: done.succeeded(),
        logged_in,
        label,
    })
}

pub(crate) fn email_of(
    inputs: &coqui_acp_api::guatiao::Value,
) -> Result<Option<String>, ProviderError> {
    let WebInputs { email } = settings_as(inputs)?;
    match email {
        None => Ok(None),
        // The address is an argument of the command line: one that starts with a dash would be read as a flag.
        Some(email)
            if !email.is_empty()
                && email.len() <= 254
                && !email.starts_with('-')
                && !email.chars().any(|c| c.is_control() || c.is_whitespace()) =>
        {
            Ok(Some(email))
        }
        Some(_) => Err(failure(
            Status::GUATIAO_ERR_BAD_VALUE,
            "that is not an address",
        )),
    }
}

/// What a sign-in needs, gathered before the worker starts.
struct Plan {
    method: LoginMethodInfo,
    email: Option<String>,
    dir: String,
    executable: OsString,
    limit: Duration,
    finish_limit: Duration,
}

fn plan(
    executable: &OsString,
    request: &LoginRequest,
    command_limit: Duration,
    finish_limit: Duration,
    files: &Files,
) -> Result<Plan, ProviderError> {
    if request.method == LONG_LIVED_TOKEN {
        return Err(failure(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "`claude setup-token` needs a terminal and its prompts were not recorded, so this provider cannot run it",
        ));
    }
    let catalog = accounts::offer();
    let Some(method) = catalog.logins.iter().find(|m| m.id == request.method) else {
        return Err(failure(
            Status::GUATIAO_ERR_BAD_VALUE,
            "this provider has no such sign-in method",
        ));
    };
    if request.state_dir.is_empty() {
        return Err(failure(
            Status::GUATIAO_ERR_BAD_VALUE,
            "a sign-in needs a directory to run in",
        ));
    }
    let email = email_of(&request.inputs)?;
    if !files.available() {
        return Err(failure(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "this spawner serves no private files, which a sign-in reads its result from",
        ));
    }
    Ok(Plan {
        method: method.clone(),
        email,
        dir: request.state_dir.clone(),
        executable: executable.clone(),
        limit: command_limit,
        finish_limit,
    })
}

/// Signs in as `request` says.
///
/// # Errors
///
/// `BAD_VALUE` for a method it does not list or a key Claude Code refuses (`login refused: ...`); `UNSUPPORTED`
/// for a method it cannot run; `GONE` for `login cancelled` and `login timed out`, answered within a moment of
/// either; `INTERNAL` otherwise, with a reason that holds no input and no address.
pub(crate) fn login(
    executable: &OsString,
    command_limit: Duration,
    finish_limit: Duration,
    request: &LoginRequest,
    spawner: Object<dyn ProcessSpawner>,
    prompter: Object<dyn LoginPrompter>,
) -> Result<LoginOutcome, ProviderError> {
    let spawner = Arc::new(spawner);
    let plan = {
        let files = Files::new(Arc::clone(&spawner));
        plan(executable, request, command_limit, finish_limit, &files)?
    };
    supervise(
        spawner,
        prompter,
        request.timeout_ms,
        Box::new(move |spawner, prompter, job| work(&plan, spawner, prompter, job)),
    )
}

fn work(
    plan: &Plan,
    spawner: &Arc<Object<dyn ProcessSpawner>>,
    prompter: &Arc<Object<dyn LoginPrompter>>,
    job: &Job,
) -> Result<LoginOutcome, ProviderError> {
    let files = Files::new(Arc::clone(spawner));
    let spawn = ThroughSpawner::shared(Arc::clone(spawner));
    let dir = ("CLAUDE_CONFIG_DIR".to_string(), plan.dir.clone());
    match plan.method.id.as_str() {
        SUBSCRIPTION | CONSOLE_METHOD => {
            let (flag, produces) = if plan.method.id == SUBSCRIPTION {
                ("--claudeai", LOGIN)
            } else {
                ("--console", CONSOLE)
            };
            let mut args = vec!["auth", "login", flag];
            if let Some(email) = &plan.email {
                args.push("--email");
                args.push(email);
            }
            let launch = command(&plan.executable, &args, core::slice::from_ref(&dir));
            let cli = job.start(&spawn, &launch)?;
            web(plan, &files, &spawn, prompter, job, &cli, produces, &dir)
        }
        _ => Err(failure(
            Status::GUATIAO_ERR_BAD_VALUE,
            "this provider has no such sign-in method",
        )),
    }
}

/// Everything the command printed so far, as text.
fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Appends `piece` into `out`, keeping at most the last `OUTPUT` bytes.
fn append_output(out: &mut String, piece: &[u8]) {
    out.push_str(&text_of(piece));
    if out.len() > OUTPUT {
        let mut cut = out.len() - OUTPUT;
        while !out.is_char_boundary(cut) {
            cut += 1;
        }
        out.drain(..cut);
    }
}

enum AskOutcome {
    Code(SecretText),
    Ended,
}

enum AfterCode {
    Ended,
    Refused(String),
}

fn has_complete_line(text: &str) -> bool {
    text.rsplit_once('\n')
        .is_some_and(|(completed, _)| !plain(completed).trim().is_empty())
}

fn ask_code(
    prompter: &Arc<Object<dyn LoginPrompter>>,
    job: &Job,
    cli: &Cli,
    printed: &mut String,
    problem: Option<&str>,
) -> Result<AskOutcome, ProviderError> {
    // Claude Code also listens on this machine for the browser's redirect, and then signs in and ends without a code:
    // the form is asked on a thread of its own, so that the command's end is watched while the person has it open.
    let (sender, receiver) = mpsc::channel();
    {
        let prompter = Arc::clone(prompter);
        let description = match problem {
            Some(problem) => format!("{problem} {CODE_HELP}"),
            None => CODE_HELP.to_string(),
        };
        let form = LoginForm::secret_described(
            "Paste the code the page shows after you authorize",
            "code",
            "Code",
            &description,
        );
        track(
            std::thread::Builder::new()
                .name("coqui-acp-login-ask".into())
                .spawn(move || {
                    let _ = sender.send(asked(prompter.ask(form)));
                })
                .map_err(|_| ProviderError::internal("no thread to ask on"))?,
        );
    }
    loop {
        match receiver.try_recv() {
            Ok(answer) => {
                job.check()?;
                let answer = answer?;
                return Ok(AskOutcome::Code(SecretText::new(
                    answer
                        .secrets
                        .expose()
                        .get("code")
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                )));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err(ProviderError::internal(
                    "the form was dropped without an answer",
                ));
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
        match cli.next(Duration::from_millis(100)) {
            Next::Piece(piece) => append_output(printed, &piece.bytes),
            Next::Idle => job.check()?,
            Next::Ended => return Ok(AskOutcome::Ended),
        }
    }
}

fn wait_after_code(
    job: &Job,
    cli: &Cli,
    finish_limit: Duration,
    printed: &mut String,
    after_code: &mut String,
    secrets: &[SecretText],
) -> Result<AfterCode, ProviderError> {
    let secret_refs: Vec<&str> = secrets.iter().map(|code| &**code).collect();
    let mut stderr = String::new();
    let mut settle_until: Option<Instant> = None;
    let deadline = Instant::now() + finish_limit;
    loop {
        job.check()?;
        if let Some(until) = settle_until {
            if cli.exit().is_some() {
                return Ok(AfterCode::Ended);
            }
            if Instant::now() >= until {
                return Ok(AfterCode::Refused(reason(&stderr, &secret_refs)));
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            cli.kill();
            return Err(ProviderError::internal(&format!(
                "Claude Code did not finish signing in after the code was sent: {}",
                reason(after_code, &secret_refs)
            )));
        }
        let mut wait = left.min(Duration::from_millis(100));
        if let Some(until) = settle_until {
            wait = wait.min(until.saturating_duration_since(Instant::now()));
        }
        match cli.next(wait) {
            Next::Piece(piece) => {
                append_output(printed, &piece.bytes);
                append_output(after_code, &piece.bytes);
                if piece.error {
                    append_output(&mut stderr, &piece.bytes);
                    if settle_until.is_none() && has_complete_line(&stderr) {
                        settle_until = Some(Instant::now() + STDERR_SETTLE);
                    }
                }
            }
            Next::Idle => job.check()?,
            Next::Ended => return Ok(AfterCode::Ended),
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one sign-in's parts, handed down once"
)]
fn web(
    plan: &Plan,
    files: &Files,
    spawn: &ThroughSpawner,
    prompter: &Arc<Object<dyn LoginPrompter>>,
    job: &Job,
    cli: &Arc<Cli>,
    produces: &str,
    dir: &(String, String),
) -> Result<LoginOutcome, ProviderError> {
    // Claude Code signs subscription accounts in at claude.com or claude.ai; what the command prints cannot send the person elsewhere.
    let host = accounts::offer()
        .kind(produces)
        .and_then(|kind| kind.endpoints.iter().find(|slot| slot.purpose == AUTH))
        .and_then(|slot| slot.default.as_deref().and_then(host_of));
    let mut hosts: Vec<&str> = host.iter().map(String::as_str).collect();
    if produces == LOGIN && !hosts.contains(&"claude.ai") {
        hosts.push("claude.ai");
    }
    let mut seen: Vec<u8> = Vec::new();
    let mut url = None;
    while url.is_none() {
        match cli.next(Duration::from_millis(100)) {
            Next::Piece(piece) => {
                seen.extend_from_slice(&piece.bytes);
                seen.truncate(OUTPUT);
                let shown = text_of(&seen);
                // The address is whole once something follows it.
                if shown.contains("Paste") || shown.contains('\n') {
                    url = address_in(&shown, &hosts);
                }
            }
            Next::Idle => job.check()?,
            Next::Ended => {
                return Err(ProviderError::internal(
                    "Claude Code ended without printing a page to sign in at",
                ));
            }
        }
    }
    job.check()?;
    let url = url.unwrap_or_default();
    asked(prompter.open_url(OpenUrl::new(url.clone())))?;
    job.check()?;
    let mut printed = String::new();
    let mut after_code = String::new();
    let mut secrets: Vec<SecretText> = Vec::new();
    let mut problem: Option<String> = None;
    let mut attempt = 0;
    for asks in 1..=MAX_ASKS {
        let code = match ask_code(prompter, job, cli, &mut printed, problem.as_deref())? {
            AskOutcome::Code(code) => code,
            AskOutcome::Ended => break,
        };
        job.check()?;
        if code.is_empty() {
            cli.kill();
            return Err(failure(
                Status::GUATIAO_ERR_BAD_VALUE,
                "login refused: no code was given",
            ));
        }
        let code = SecretText::new(completed(&code, &url));
        // Both methods show a code made of the authorization code, a `#` and the state, and the redirect flow asks for
        // none (its command ends before any answer); an answer without a `#` is never what Claude Code waits for, so
        // it is turned back before it is sent, and does not count as one of Claude Code's refusals.
        if !code.contains('#') {
            let why = not_the_code(&code);
            if asks >= MAX_ASKS {
                cli.kill();
                return Err(failure(
                    Status::GUATIAO_ERR_BAD_VALUE,
                    &format!("login refused: {why}"),
                ));
            }
            problem = Some(why);
            continue;
        }
        attempt += 1;
        secrets.push(code);
        let mut line = format!("{}\n", &**secrets.last().expect("just pushed"));
        let written = cli.write(line.as_bytes());
        line.wipe();
        // A command that signed in by the redirect while the code was typed has stopped reading: its exit says how it went.
        if written.is_err() {
            if cli.wait(Duration::from_secs(5)).is_some() {
                break;
            }
            return Err(ProviderError::internal(
                "Claude Code stopped reading before the code was given",
            ));
        }
        // Keep standard input open while `claude auth login` finishes: `readline` fires on `\n` without EOF, and
        // non-TTY EOF is ignored by Claude Code when no code was accepted. A line on standard error while running
        // means the code was refused and Claude Code is still waiting for another.
        match wait_after_code(
            job,
            cli,
            plan.finish_limit,
            &mut printed,
            &mut after_code,
            &secrets,
        )? {
            AfterCode::Ended => break,
            AfterCode::Refused(why) => {
                if attempt >= MAX_CODE_ATTEMPTS {
                    cli.kill();
                    return Err(failure(
                        Status::GUATIAO_ERR_BAD_VALUE,
                        &format!("login refused: {why}"),
                    ));
                }
                problem = Some(why);
            }
        }
    }
    job.check()?;
    let secret_refs: Vec<&str> = secrets.iter().map(|code| &**code).collect();
    let exit = cli.wait(Duration::from_secs(5));
    if exit.is_none_or(|exit| exit.code != Some(0)) {
        return Err(failure(
            Status::GUATIAO_ERR_BAD_VALUE,
            &format!("login refused: {}", reason(&printed, &secret_refs)),
        ));
    }
    let text = files
        .read(CREDENTIALS_FILE)?
        .unwrap_or_else(|| SecretText::new(String::new()));
    if !accounts::usable(&text) {
        return Err(ProviderError::internal(
            "Claude Code signed in but wrote no login",
        ));
    }
    let expires = accounts::expires(&text);
    let mut credentials = Credentials::new();
    credentials.insert(FILE_KEY, text.to_string());
    let mut outcome = LoginOutcome::new(produces, credentials);
    outcome.expires_at = expires;
    // `auth status` asks no model: it checks the login Claude Code has just written.
    if let Ok(checked) = status(
        spawn,
        &plan.executable,
        core::slice::from_ref(dir),
        plan.limit,
        Some(job),
    ) {
        outcome.checked = checked.exited_ok && checked.logged_in;
        outcome.label = checked.label;
    }
    Ok(outcome)
}

/// Renews the login in `request` with no model turn: `claude auth status` refreshes a login within five minutes of its
/// end, and the file it keeps is read afterwards. A login in the directory that is newer than the grant's is answered
/// as the renewal it is, whatever the window says.
///
/// # Errors
///
/// `BAD_VALUE` for an account it does not take; `UNSUPPORTED` for a kind with no renewal; `GONE` when the login is
/// lost (a file missing, blank or blanked by a refused refresh); `INTERNAL` when Claude Code could not be asked.
pub(crate) fn renew(
    accounts: &Arc<Accounts>,
    executable: &OsString,
    command_limit: Duration,
    request: &RenewRequest,
    spawner: Object<dyn ProcessSpawner>,
) -> Result<RenewReport, ProviderError> {
    accounts::own(&request.account)?;
    let grant = &request.account;
    if !accounts::offer()
        .kind(&grant.kind)
        .is_some_and(|kind| kind.renews)
    {
        return Err(failure(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "Claude Code renews only a login it keeps in a configuration directory; this kind holds a credential that does not expire in a way that can be renewed",
        ));
    }
    let applied = accounts::plan(grant)?;
    let spawner = Arc::new(spawner);
    let files = Files::new(Arc::clone(&spawner));
    if !files.available() {
        return Err(failure(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "this spawner serves no private files, which a login is kept in",
        ));
    }
    let dir = applied.dir.clone().unwrap_or_default();
    // The login is looked at as it is: a file the person or Claude Code lost is lost, and the grant's copy is not put
    // back in its place.
    let hold = accounts.observe(
        files,
        None,
        &grant.id,
        &dir,
        grant.revision,
        grant.credentials.expose(),
        applied.watched.clone(),
    )?;
    let lost = |hold: &coqui_acp_harness::account::Hold| {
        hold.look()?;
        match hold.lost() {
            Some(why) => Err(ProviderError::gone(&format!("the login is lost: {why}"))),
            None => Ok(()),
        }
    };
    lost(&hold)?;
    let before = hold.credentials()?;
    // A login newer than the grant (renewed by the harness since the host stored its copy) is what the host needs now,
    // whatever the window says: the copy it holds may have a spent refresh token.
    if before.expose().get(FILE_KEY) != grant.credentials.expose().get(FILE_KEY) {
        let expires_at = hold.expires_at();
        hold.finish();
        let mut report = RenewReport::renewed(before.expose().clone());
        report.expires_at = expires_at;
        return Ok(report);
    }
    let text = SecretText::new(
        before
            .expose()
            .get(FILE_KEY)
            .unwrap_or_default()
            .to_string(),
    );
    if let Some(ends) = accounts::expires_ms(&text) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|since| i64::try_from(since.as_millis()).ok())
            .unwrap_or(0);
        if ends - now > REFRESH_WINDOW_MS {
            return Ok(unchanged(
                grant,
                &format!(
                    "the login runs until {}, and Claude Code refreshes one only in its last five minutes",
                    rfc3339_ms(ends)
                ),
            ));
        }
    }
    let spawn = ThroughSpawner::shared(spawner);
    let checked = status(&spawn, executable, &applied.set, command_limit, None)?;
    lost(&hold)?;
    if !checked.exited_ok {
        return Err(ProviderError::internal(
            "Claude Code could not check the login",
        ));
    }
    let after = hold.credentials()?;
    let expires_at = hold.expires_at();
    hold.finish();
    if after.expose().get(FILE_KEY) == grant.credentials.expose().get(FILE_KEY) {
        return Ok(unchanged(grant, "Claude Code kept the login as it was"));
    }
    let mut report = RenewReport::renewed(after.expose().clone());
    report.expires_at = expires_at;
    Ok(report)
}

fn unchanged(grant: &coqui_acp_api::AccountGrant, why: &str) -> RenewReport {
    let mut report = RenewReport::unchanged(why);
    // The expiry of the copy the host holds, when its text says.
    report.expires_at = grant
        .credentials
        .expose()
        .get(FILE_KEY)
        .and_then(accounts::expires);
    report
}

#[cfg(test)]
mod code_tests {
    use super::completed;

    const PAGE: &str =
        "https://claude.com/cai/oauth/authorize?code=true&code_challenge=c&state=the-state";
    const CODE: &str = "0123456789abcdefghijklmnopqrstuvwxyz-_AB";

    #[test]
    fn a_state_that_was_not_copied_is_the_one_of_the_page() {
        let whole = format!("{CODE}#the-state");
        for answer in [
            CODE.to_string(),
            format!("{CODE}#"),
            format!("{CODE}#the-"),
            whole.clone(),
        ] {
            assert_eq!(completed(&answer, PAGE), whole);
        }
        // Without a code challenge the state is all that ties the code to this sign-in.
        let unbound = "https://claude.com/cai/oauth/authorize?code=true&state=the-state";
        assert_eq!(completed(CODE, unbound), CODE);
    }

    #[test]
    fn the_address_the_browser_ended_on_holds_the_code() {
        let ended =
            format!("https://platform.claude.com/oauth/code/callback?code={CODE}&state=the-state");
        assert_eq!(completed(&ended, PAGE), format!("{CODE}#the-state"));
        assert_eq!(completed(PAGE, PAGE), PAGE);
    }

    #[test]
    fn a_piece_another_sign_in_s_code_and_the_state_alone_are_left_as_they_are() {
        for answer in [
            "482913",
            "abcdefghijkl",
            "the-state",
            &format!("{CODE}#other"),
        ] {
            assert_eq!(completed(answer, PAGE), answer);
        }
        let long = "s".repeat(43);
        let page = format!("https://claude.com/x?code_challenge=c&state={long}");
        assert_eq!(completed(&long, &page), long);
    }
}

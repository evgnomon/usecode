// License-Identifier: HGL
// Copyright (C) The uzcode Authors (see AUTHORS)

//! `uz --drive` (or `UZ_DRIVE=1`, or `drive: true` under `uz:` in
//! `config.yaml`): uz drives instead of waiting to be driven.
//!
//! - It suggests. When the session starts, and after each task the user
//!   gives it, uz sends the model a "what next" turn of its own. That turn
//!   carries the open milestones of the forge repo and what uz has learned
//!   about the user. The model asks one question, its best pick first, or a
//!   few short ones when it can't tell what the user wants.
//! - It learns. The answers to those questions go in
//!   `~/.local/state/uzcode/drive.md`, and so do the notes the model makes
//!   with `drive remember`. The next suggestion reads them.
//! - It follows a milestone. When the user picks one, the model calls
//!   `drive follow`, and uz loops over the milestone's issues. For each one
//!   it takes the oldest open issue nothing open blocks, clears the context,
//!   and hands the model the milestone's goal with the issue and its
//!   comments. After the turn it checks the issue on the forge. An issue
//!   still open after two tries is skipped. If the open count hasn't gone
//!   down in three issues, a triage turn trims the milestone. Once nothing
//!   is open, a review turn closes the milestone or adds what's missing.
//!   Esc stops the loop.
//!
//! Where milestones come from is `--drive-repo` (`UZ_DRIVE_REPO`,
//! `drive_repo:`): a whole forge (`git.clusterlean.com`, every repo the
//! token sees), an owner on it (`git.clusterlean.com/uzcode`) or one repo
//! (`git.clusterlean.com/uzcode/uzcode`); else the `origin` of the repo uz
//! starts in. The token is `UZ_DRIVE_TOKEN`, else forgejo-cli's (`fj`).

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use super::out;

/// `--drive` is on; set once at start.
pub static DRIVE: AtomicBool = AtomicBool::new(false);

/// A "what next" turn is running, so its questions and answers are kept.
static SUGGESTING: AtomicBool = AtomicBool::new(false);

/// The milestone `drive follow` picked, its repo and number, for the loop
/// to start on once the turn is over.
static WANT: Mutex<Option<(String, u64)>> = Mutex::new(None);

/// The repo of the milestone the loop follows, for the `drive` tool's
/// actions that name no repo.
static FOLLOWING: Mutex<Option<String>> = Mutex::new(None);

/// How many issues in a row may leave the open count where it was before
/// a triage turn.
const STUCK_AFTER: usize = 3;
/// How many tries an issue gets before it is skipped.
const TRIES: u32 = 2;
/// The most lines of `drive.md` a suggestion reads, the newest.
const KNOWN_LINES: usize = 40;

pub(super) fn on() -> bool {
    DRIVE.load(Ordering::Relaxed)
}

fn note(text: &str) {
    out::note(&format!("drive: {text}"));
}

/// The next line uz sends on its own, and how.
pub(super) struct Step {
    pub line: String,
    /// The context is cleared before the line goes.
    pub fresh: bool,
    /// It is a "what next" turn.
    pub suggesting: bool,
}

/// What the loop knows about the milestone it follows.
struct Follow {
    /// `owner/name`.
    repo: String,
    id: u64,
    title: String,
    goal: String,
    last: Last,
    tries: BTreeMap<u64, u32>,
    skipped: BTreeSet<u64>,
    /// The open count when following began and after each issue.
    counts: Vec<usize>,
    /// `counts.len()` at the last triage.
    triaged: usize,
    reviewed: bool,
}

/// What the loop sent last.
#[derive(Clone, Copy, PartialEq)]
enum Last {
    Nothing,
    Issue(u64),
    Other,
}

/// The driver: what it sends next, and the milestone it follows.
#[derive(Default)]
pub(super) struct Drive {
    suggest: bool,
    /// At least one suggestion went out in this session.
    suggested: bool,
    follow: Option<Follow>,
}

impl Drive {
    /// A driver that comes with a suggestion first.
    pub(super) fn new() -> Self {
        Self {
            suggest: true,
            ..Self::default()
        }
    }

    /// The user's own task is done: a suggestion comes next.
    pub(super) fn after_task(&mut self) {
        if self.follow.is_none() {
            self.suggest = true;
        }
    }

    /// The user stopped what uz sent, or it failed: the prompt is theirs.
    pub(super) fn stopped(&mut self) {
        take_want();
        self.suggest = false;
        set_following(None);
        if let Some(follow) = self.follow.take() {
            note(&format!("stopped following \"{}\"", follow.title));
        }
    }

    /// The line to send next, if uz has one; else the user's turn.
    pub(super) async fn next(&mut self) -> Option<Step> {
        if let Some((repo, id)) = take_want()
            && let Err(err) = self.begin(&repo, id).await
        {
            note(&format!("can't follow milestone {id} of {repo}: {err:#}"));
        }
        if self.follow.is_some() {
            match self.follow_step().await {
                Ok(Some(step)) => return Some(step),
                Ok(None) => {
                    self.follow = None;
                    set_following(None);
                    self.suggest = true;
                }
                Err(err) => {
                    note(&format!("{err:#}"));
                    self.follow = None;
                    set_following(None);
                    return None;
                }
            }
        }
        if !std::mem::take(&mut self.suggest) {
            return None;
        }
        note("what next");
        let first = !std::mem::replace(&mut self.suggested, true);
        Some(Step {
            line: suggest_prompt(first).await,
            fresh: false,
            suggesting: true,
        })
    }

    async fn begin(&mut self, repo: &str, id: u64) -> Result<()> {
        let forge = forge()?;
        let milestone = forge.get(&format!("/repos/{repo}/milestones/{id}")).await?;
        let open = forge.open_issues(repo, id).await?.len();
        let title = milestone["title"].as_str().unwrap_or_default().to_string();
        note(&format!("following \"{title}\" of {repo}, {open} open"));
        set_following(Some(repo.to_string()));
        self.follow = Some(Follow {
            repo: repo.to_string(),
            id,
            title,
            goal: milestone["description"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            last: Last::Nothing,
            tries: BTreeMap::new(),
            skipped: BTreeSet::new(),
            counts: vec![open],
            triaged: 1,
            reviewed: false,
        });
        Ok(())
    }

    /// The next turn on the milestone; None once it is done or nothing left
    /// can be done without the user.
    async fn follow_step(&mut self) -> Result<Option<Step>> {
        let forge = forge()?;
        let Some(f) = self.follow.as_mut() else {
            return Ok(None);
        };
        if let Last::Issue(n) = f.last {
            let issue = forge.issue(&f.repo, n).await?;
            if issue["state"] == "closed" {
                note(&format!("#{n} closed"));
            } else {
                let tries = f.tries.entry(n).or_default();
                *tries += 1;
                if *tries >= TRIES {
                    f.skipped.insert(n);
                    note(&format!(
                        "#{n} is still open after {TRIES} tries; skipping it"
                    ));
                }
            }
        }
        let mut open = forge.open_issues(&f.repo, f.id).await?;
        if matches!(f.last, Last::Issue(_)) {
            f.counts.push(open.len());
        }
        if stuck(&f.counts, f.triaged) {
            f.triaged = f.counts.len();
            f.last = Last::Other;
            note(&format!("\"{}\" isn't getting smaller; triage", f.title));
            return Ok(Some(Step {
                line: triage_prompt(forge.host(), f),
                fresh: true,
                suggesting: false,
            }));
        }
        if open.is_empty() {
            if f.reviewed {
                note(&format!("\"{}\" is done", f.title));
                return Ok(None);
            }
            f.reviewed = true;
            f.last = Last::Other;
            note(&format!("nothing open in \"{}\"; review", f.title));
            return Ok(Some(Step {
                line: review_prompt(forge.host(), f),
                fresh: true,
                suggesting: false,
            }));
        }
        open.sort_by_key(|i| i["number"].as_u64().unwrap_or(u64::MAX));
        let mut pick = None;
        for issue in open.iter() {
            let n = issue["number"].as_u64().unwrap_or_default();
            if f.skipped.contains(&n) {
                continue;
            }
            if !forge.blocked(&f.repo, n).await {
                pick = Some(issue.clone());
                break;
            }
        }
        let Some(issue) = pick else {
            let left: Vec<String> = open
                .iter()
                .filter_map(|i| i["number"].as_u64())
                .map(|n| format!("#{n}"))
                .collect();
            note(&format!(
                "what's left in \"{}\" needs you or is blocked: {}",
                f.title,
                left.join(" ")
            ));
            return Ok(None);
        };
        let n = issue["number"].as_u64().unwrap_or_default();
        let comments = forge.comments(&f.repo, n).await.unwrap_or_default();
        f.last = Last::Issue(n);
        note(&format!(
            "#{n} {} ({} open in \"{}\")",
            issue["title"].as_str().unwrap_or_default(),
            open.len(),
            f.title
        ));
        Ok(Some(Step {
            line: issue_prompt(forge.host(), f, &issue, &comments),
            fresh: true,
            suggesting: false,
        }))
    }
}

/// Whether the open count hasn't gone down over the last [`STUCK_AFTER`]
/// issues since the last triage, `counts` starting with the count before them.
fn stuck(counts: &[usize], triaged: usize) -> bool {
    let n = counts.len();
    n >= triaged + STUCK_AFTER && n > STUCK_AFTER && counts[n - 1] >= counts[n - 1 - STUCK_AFTER]
}

fn take_want() -> Option<(String, u64)> {
    WANT.lock().unwrap_or_else(|e| e.into_inner()).take()
}

fn set_following(repo: Option<String>) {
    *FOLLOWING.lock().unwrap_or_else(|e| e.into_inner()) = repo;
}

fn following() -> Option<String> {
    FOLLOWING.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// A "what next" turn is starting (true) or over.
pub(super) fn suggesting(on: bool) {
    SUGGESTING.store(on, Ordering::Relaxed);
}

/// The user answered a question: kept when a suggestion asked it.
pub(super) fn asked(question: &str, options: &[String], answer: &str) {
    if !on() || !SUGGESTING.load(Ordering::Relaxed) {
        return;
    }
    let options = if options.is_empty() {
        String::new()
    } else {
        format!(" (offered: {})", options.join(" | "))
    };
    keep(&format!(
        "asked \"{}\"{options}; the user said \"{}\"",
        one_line(question),
        one_line(answer)
    ));
}

/// Where what uz learns about the user is kept.
fn known_path() -> Option<PathBuf> {
    super::state_dir().map(|d| d.join("drive.md"))
}

/// A dated line at the end of `drive.md`.
fn keep(line: &str) {
    let Some(path) = known_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let line = format!(
        "- {} {}\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M"),
        one_line(line)
    );
    use std::io::Write;
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(line.as_bytes()));
}

/// The newest lines of `drive.md`.
fn known() -> String {
    let text = known_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(KNOWN_LINES)..].join("\n")
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// At most `max` bytes of `text`, cut on a char boundary.
fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The `drive` tool: `follow`, `remember`, `new_milestone`, `move_issue` and
/// `close_milestone`.
pub(super) async fn tool(args: &Value) -> Result<String> {
    let arg = |k: &str| args[k].as_str().unwrap_or_default().trim().to_string();
    let repo = Some(arg("repo")).filter(|r| !r.is_empty());
    match arg("action").as_str() {
        "follow" => {
            let want = arg("milestone");
            if want.is_empty() {
                bail!("follow needs a milestone");
            }
            let (repo, milestone) = forge()?.milestone(repo.as_deref(), &want).await?;
            let title = milestone["title"].as_str().unwrap_or_default().to_string();
            keep(&format!("followed milestone \"{title}\" of {repo}"));
            let id = milestone["id"].as_u64().unwrap_or_default();
            *WANT.lock().unwrap_or_else(|e| e.into_inner()) = Some((repo.clone(), id));
            Ok(format!(
                "uz follows \"{title}\" of {repo} once this turn is over: it clears the \
                 context and starts on its first open issue. End your turn now."
            ))
        }
        "remember" => {
            let what = arg("note");
            if what.is_empty() {
                bail!("remember needs a note");
            }
            keep(&format!("note: {what}"));
            Ok("kept for the next suggestions".into())
        }
        "new_milestone" => {
            let title = arg("title");
            if title.is_empty() {
                bail!("new_milestone needs a title");
            }
            let forge = forge()?;
            let repo = forge.repo_for(repo).await?;
            let made = forge
                .new_milestone(&repo, &title, &arg("description"))
                .await?;
            note(&format!("new milestone \"{title}\" in {repo}"));
            Ok(format!(
                "milestone {} \"{title}\" made in {repo}",
                made["id"].as_u64().unwrap_or_default()
            ))
        }
        "move_issue" => {
            let issue = args["issue"]
                .as_u64()
                .or_else(|| arg("issue").trim_start_matches('#').parse().ok())
                .context("move_issue needs an issue number")?;
            let forge = forge()?;
            let repo = forge.repo_for(repo).await?;
            let (_, milestone) = forge.milestone(Some(&repo), &arg("milestone")).await?;
            let id = milestone["id"].as_u64().unwrap_or_default();
            forge.move_issue(&repo, issue, id).await?;
            Ok(format!(
                "{repo}#{issue} moved to \"{}\"",
                milestone["title"].as_str().unwrap_or_default()
            ))
        }
        "close_milestone" => {
            let forge = forge()?;
            let repo = repo.or_else(following);
            let (repo, milestone) = forge.milestone(repo.as_deref(), &arg("milestone")).await?;
            let id = milestone["id"].as_u64().unwrap_or_default();
            forge.close_milestone(&repo, id).await?;
            let title = milestone["title"].as_str().unwrap_or_default();
            note(&format!("closed milestone \"{title}\" of {repo}"));
            Ok(format!("\"{title}\" of {repo} closed"))
        }
        other => Err(anyhow!(
            "there is no drive action '{other}'; one of follow, remember, new_milestone, \
             move_issue, close_milestone"
        )),
    }
}

/// The `drive` tool, for the model when `--drive` is on.
pub(super) fn tool_spec() -> Value {
    let string = |description: &str| json!({"type": "string", "description": description});
    json!({"type": "function", "function": {
        "name": "drive",
        "description": "uz drives this session (`uz --drive`): it suggests what to do next \
                        and follows a milestone of the forge issue by issue, clearing the \
                        context between issues. Milestones live in repos (owner/name) on \
                        the forge. follow starts the loop on a milestone once this turn is \
                        over (call it when the user picked one, then end your turn). \
                        remember keeps a short note on what the user likes, wants or turned \
                        down, for later suggestions. new_milestone makes a milestone (title, \
                        description with its goal), for work the current goal doesn't need; \
                        move_issue moves an issue to a milestone of its repo; \
                        close_milestone closes one whose goal is met. Without repo, they act \
                        on the repo of the milestone being followed.",
        "parameters": {"type": "object", "properties": {
            "action": {
                "type": "string",
                "enum": ["follow", "remember", "new_milestone", "move_issue", "close_milestone"],
                "description": "what to do",
            },
            "repo": string("owner/name of the repo the milestone or issue is in; needed when \
                            a title is in more than one repo, or nothing is followed"),
            "milestone": string("the milestone's title or number, for follow, move_issue \
                                 and close_milestone"),
            "note": string("for remember, what to keep, in one line"),
            "title": string("for new_milestone, its title"),
            "description": string("for new_milestone, its goal and what done means"),
            "issue": {"type": "integer", "description": "for move_issue, the issue's number"},
        }, "required": ["action"]},
    }})
}

/// The "what next" turn.
async fn suggest_prompt(first: bool) -> String {
    let milestones = match forge() {
        Ok(forge) => match forge.milestones().await {
            Ok(list) => format!(
                "Open milestones on {}, the last updated first:\n{}",
                forge.scope(),
                milestone_lines(list)
            ),
            Err(err) => format!("The milestones on {} can't be read: {err:#}", forge.scope()),
        },
        Err(err) => format!("There is no forge to read milestones from: {err:#}"),
    };
    let known = match known() {
        k if k.is_empty() => "Nothing yet: this is the first time.".to_string(),
        k => k,
    };
    let when = if first {
        "The session just started; the user hasn't said anything yet."
    } else {
        "The user's last task (above) is done."
    };
    format!(
        "[uz --drive] What next? You drive this session: read the user and suggest what they \
         most likely want to do now, so all they have to do is say yes.\n\n{when}\n\n\
         {milestones}\n\nWhat uz has learned about the user, the newest last:\n{known}\n\n\
         First work out what makes sense, quietly: the milestone the last task touched, the \
         one closest to its goal, what the user picked and turned down before, what has been \
         left too long. Look around if it helps (git log, the issues), but briefly. Then call \
         ask_user once: the options are your picks, the best first, each a short line with \
         why; the last option is \"not now\". When you can't tell what they want, ask one or \
         two short questions instead, to find out. When they pick a milestone, call drive \
         with action follow, its repo and the milestone, and end your turn: uz takes it from \
         there. When they give you a task instead, do it. When they say \"not now\", end the \
         turn with a word, nothing more. When you learn something that will hold (what they \
         care about, what they never want), call drive remember."
    )
}

fn milestone_lines(mut list: Vec<(String, Value)>) -> String {
    if list.is_empty() {
        return "(none)".into();
    }
    list.sort_by(|(_, a), (_, b)| b["updated_at"].as_str().cmp(&a["updated_at"].as_str()));
    list.iter()
        .map(|(repo, m)| {
            format!(
                "- {repo}: \"{}\" (number {}): {} open, {} closed, updated {}. {}",
                m["title"].as_str().unwrap_or_default(),
                m["id"].as_u64().unwrap_or_default(),
                m["open_issues"].as_u64().unwrap_or_default(),
                m["closed_issues"].as_u64().unwrap_or_default(),
                m["updated_at"]
                    .as_str()
                    .unwrap_or_default()
                    .get(..10)
                    .unwrap_or_default(),
                cut(
                    &one_line(m["description"].as_str().unwrap_or_default()),
                    300
                )
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What every turn on a milestone starts with.
fn milestone_head(host: &str, f: &Follow) -> String {
    let goal = match f.goal.trim() {
        "" => "(the milestone has no description; its title is the goal)".to_string(),
        goal => cut(goal, 4000),
    };
    format!(
        "[uz --drive] You are following the milestone \"{}\" (number {}) of {host}/{}. Its \
         issues are in that repo (fj -H {host} ... -r {}). Its goal:\n\n{goal}\n\n",
        f.title, f.id, f.repo, f.repo
    )
}

fn issue_prompt(host: &str, f: &Follow, issue: &Value, comments: &[Value]) -> String {
    let n = issue["number"].as_u64().unwrap_or_default();
    let mut text = milestone_head(host, f);
    text.push_str(&format!(
        "Work on issue {}#{n}: {}\n\n{}\n",
        f.repo,
        issue["title"].as_str().unwrap_or_default(),
        cut(issue["body"].as_str().unwrap_or_default().trim(), 8000)
    ));
    let recent = &comments[comments.len().saturating_sub(5)..];
    if !recent.is_empty() {
        text.push_str(&format!(
            "\nThe last {} of its {} comments:\n",
            recent.len(),
            comments.len()
        ));
        for c in recent {
            text.push_str(&format!(
                "\n{} wrote:\n{}\n",
                c["user"]["login"].as_str().unwrap_or("someone"),
                cut(c["body"].as_str().unwrap_or_default().trim(), 2000)
            ));
        }
    }
    if f.tries.get(&n).copied().unwrap_or(0) > 0 {
        text.push_str(
            "\nThis is its second try: the last one left it open. If it's too big, split it \
             into issues in this milestone and do the first; if it needs the user, ask them.\n",
        );
    }
    text.push_str(&format!(
        "\nFinish it the way a task ends here: build, commit, push, and close the issue \
         (Fixes {}#{n} from another repo, Fixes #{n} from its own), or comment on it what's \
         done and what's left. Open a new issue in this milestone only when its goal needs \
         it, and say which part of the goal; work the goal doesn't need goes in a follow-up \
         milestone (drive new_milestone, then fj issue create -r {} --milestone, or drive \
         move_issue). Ask the user only for a decision. When this issue is done, end your \
         turn: uz clears the context and picks the next one.\n",
        f.repo, f.repo
    ));
    text
}

fn triage_prompt(host: &str, f: &Follow) -> String {
    let counts: Vec<String> = f.counts.iter().map(|c| c.to_string()).collect();
    format!(
        "{}The open count of this milestone hasn't gone down over the last {STUCK_AFTER} \
         issues ({}). Triage it, without working on any issue: list its open issues \
         (fj -H {host} issue search -r {} -m \"{}\"), merge the ones that overlap, close the \
         ones the goal doesn't need, and move what can wait to a follow-up milestone (drive \
         new_milestone, drive move_issue). Leave only what the goal needs, each small enough \
         to close in one session. Then end your turn with what you changed, in a few lines.",
        milestone_head(host, f),
        counts.join(" → "),
        f.repo,
        f.title
    )
}

fn review_prompt(host: &str, f: &Follow) -> String {
    format!(
        "{}Nothing is open in this milestone now. Review it: check its goal against the code \
         and the closed issues (fj -H {host} issue search -r {} -s closed -m \"{}\"). If the \
         goal is met, close the milestone with drive close_milestone. If it isn't, open only \
         the issues still missing, in this milestone (fj -H {host} issue create -r {} \
         --milestone \"{}\"), each small enough to close in one session. Then end your turn.",
        milestone_head(host, f),
        f.repo,
        f.title,
        f.repo,
        f.title
    )
}

/// A Forgejo, with a token for its API, and the part of it `--drive` reads:
/// all of it, one owner's repos or one repo.
struct Forge {
    /// `https://git.example.com`.
    base: String,
    owner: Option<String>,
    name: Option<String>,
    token: String,
}

/// The forge `--drive` reads and changes, found once.
fn forge() -> Result<&'static Forge> {
    static FORGE: OnceLock<std::result::Result<Forge, String>> = OnceLock::new();
    FORGE
        .get_or_init(|| find_forge().map_err(|e| format!("{e:#}")))
        .as_ref()
        .map_err(|e| anyhow!("{e}"))
}

fn find_forge() -> Result<Forge> {
    let scope = match crate::flag::value(None, "--drive-repo") {
        Some(scope) => scope,
        None => origin().context(
            "nowhere to take milestones from: set --drive-repo (UZ_DRIVE_REPO, drive_repo: \
             under uz:) to a forge, an owner on it or a repo, or start uz in a repo whose \
             origin is on a Forgejo",
        )?,
    };
    let (base, owner, name) =
        parse_scope(&scope).with_context(|| format!("'{scope}' is not on a forge"))?;
    let host = base.split("://").nth(1).unwrap_or(&base).to_string();
    let token = match std::env::var("UZ_DRIVE_TOKEN") {
        Ok(token) if !token.trim().is_empty() => token,
        _ => fj_token(&host).with_context(|| {
            format!("no token for {host}: set UZ_DRIVE_TOKEN or log in with fj")
        })?,
    };
    Ok(Forge {
        base,
        owner,
        name,
        token: token.trim().to_string(),
    })
}

/// The `origin` URL of the repo uz runs in.
fn origin() -> Option<String> {
    let out = std::process::Command::new("git")
        .args(["config", "--get", "remote.origin.url"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !url.is_empty()).then_some(url)
}

/// forgejo-cli's token for `host`, from its `keys.json`.
fn fj_token(host: &str) -> Option<String> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    let text = std::fs::read_to_string(data.join("forgejo-cli/keys.json")).ok()?;
    let keys: Value = serde_json::from_str(&text).ok()?;
    keys["hosts"][host]["token"].as_str().map(String::from)
}

/// The base URL, and the owner and name when given, of a forge written as
/// `host`, `host/owner` or `host/owner/name`, as an https URL, as
/// `git@host:owner/name.git` or as `ssh://git@host:port/owner/name`.
type Scope = (String, Option<String>, Option<String>);

fn parse_scope(scope: &str) -> Option<Scope> {
    let scope = scope.trim().trim_end_matches('/');
    let scope = scope.strip_suffix(".git").unwrap_or(scope);
    let (scheme, rest) = if let Some(rest) = scope.strip_prefix("https://") {
        ("https", rest.to_string())
    } else if let Some(rest) = scope.strip_prefix("http://") {
        ("http", rest.to_string())
    } else if let Some(rest) = scope.strip_prefix("ssh://") {
        let rest = rest.split_once('@').map_or(rest, |(_, r)| r);
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.split(':').next()?;
        ("https", format!("{host}/{path}"))
    } else if let Some((user_host, path)) = scope.split_once(':')
        && !path.starts_with('/')
        && user_host.contains('@')
    {
        let host = user_host.split_once('@')?.1;
        ("https", format!("{host}/{path}"))
    } else {
        ("https", scope.to_string())
    };
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let host = parts.next()?;
    // A host has a dot or a port, or is localhost: `uzcode/uzcode` is not one.
    if !(host.contains('.') || host.contains(':') || host == "localhost") {
        return None;
    }
    let owner = parts.next().map(String::from);
    let name = parts.next().map(String::from);
    if parts.next().is_some() {
        return None;
    }
    Some((format!("{scheme}://{host}"), owner, name))
}

impl Forge {
    fn host(&self) -> &str {
        self.base.split("://").nth(1).unwrap_or(&self.base)
    }

    /// What it reads: `host`, `host/owner` or `host/owner/name`.
    fn scope(&self) -> String {
        [
            Some(self.host()),
            self.owner.as_deref(),
            self.name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("/")
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let url = format!("{}/api/v1{path}", self.base);
        let what = format!("{method} {path}");
        let mut req = super::client()
            .request(method, url)
            .header("Authorization", format!("token {}", self.token))
            .header("Accept", "application/json")
            .timeout(std::time::Duration::from_secs(30));
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req.send().await.with_context(|| what.clone())?;
        let status = resp.status();
        let text = resp.text().await.with_context(|| what.clone())?;
        if !status.is_success() {
            bail!("{what}: {} {}", status.as_u16(), cut(text.trim(), 300));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).with_context(|| format!("{what}: not JSON"))
    }

    async fn get(&self, path: &str) -> Result<Value> {
        self.call(reqwest::Method::GET, path, None).await
    }

    async fn list(&self, path: &str) -> Result<Vec<Value>> {
        match self.get(path).await? {
            Value::Array(list) => Ok(list),
            _ => Ok(Vec::new()),
        }
    }

    /// The repos it reads, `owner/name`: the one, or every one the token
    /// sees (of the owner, if one is given) that has issues and isn't archived.
    async fn repos(&self) -> Result<Vec<String>> {
        if let (Some(owner), Some(name)) = (&self.owner, &self.name) {
            return Ok(vec![format!("{owner}/{name}")]);
        }
        let mut repos = Vec::new();
        for page in 1..=20 {
            let found = self
                .get(&format!("/repos/search?limit=50&page={page}"))
                .await?;
            let list = found["data"].as_array().cloned().unwrap_or_default();
            for r in &list {
                let owner = r["owner"]["login"].as_str().unwrap_or_default();
                if r["archived"] == true
                    || r["has_issues"] == false
                    || self
                        .owner
                        .as_deref()
                        .is_some_and(|o| !o.eq_ignore_ascii_case(owner))
                {
                    continue;
                }
                if let Some(full) = r["full_name"].as_str() {
                    repos.push(full.to_string());
                }
            }
            if list.len() < 50 {
                break;
            }
        }
        Ok(repos)
    }

    /// The repo an action names, else the one followed, else the only one.
    async fn repo_for(&self, repo: Option<String>) -> Result<String> {
        if let Some(repo) = repo.or_else(following) {
            return Ok(repo);
        }
        match self.repos().await?.as_slice() {
            [one] => Ok(one.clone()),
            _ => bail!("which repo? give repo (owner/name)"),
        }
    }

    /// The milestones of every repo it reads, with their repo; `state` is
    /// open or all. A repo whose milestones can't be read is left out.
    async fn milestones_in(&self, state: &str) -> Result<Vec<(String, Value)>> {
        let repos = self.repos().await?;
        let lists = futures_util::future::join_all(repos.iter().map(|repo| async move {
            self.list(&format!("/repos/{repo}/milestones?state={state}&limit=50"))
                .await
        }))
        .await;
        Ok(repos
            .into_iter()
            .zip(lists)
            .flat_map(|(repo, list)| {
                list.unwrap_or_default()
                    .into_iter()
                    .map(move |m| (repo.clone(), m))
            })
            .collect())
    }

    async fn milestones(&self) -> Result<Vec<(String, Value)>> {
        self.milestones_in("open").await
    }

    /// The milestone with this number, or this title (any case), or the one
    /// title that holds it; in `repo` if given, else in any repo it reads.
    async fn milestone(&self, repo: Option<&str>, key: &str) -> Result<(String, Value)> {
        let key = key.trim().trim_start_matches('#');
        if key.is_empty() {
            bail!("which milestone?");
        }
        if let (Some(repo), Ok(id)) = (repo, key.parse::<u64>()) {
            let m = self.get(&format!("/repos/{repo}/milestones/{id}")).await?;
            return Ok((repo.to_string(), m));
        }
        let all: Vec<(String, Value)> = match repo {
            Some(repo) => self
                .list(&format!("/repos/{repo}/milestones?state=all&limit=50"))
                .await?
                .into_iter()
                .map(|m| (repo.to_string(), m))
                .collect(),
            None => self.milestones_in("all").await?,
        };
        let title = |m: &Value| m["title"].as_str().unwrap_or_default().to_lowercase();
        let key = key.to_lowercase();
        let id = key.parse::<u64>().ok();
        let pick = |found: Vec<&(String, Value)>, what: &str| match found.as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(None),
            _ => Err(Some(anyhow!(
                "more than one milestone {what} '{key}': give its repo, or its number"
            ))),
        };
        let exact: Vec<_> = all
            .iter()
            .filter(|(_, m)| id.is_some_and(|id| m["id"] == id) || title(m) == key)
            .collect();
        match pick(exact, "is") {
            Ok(m) => return Ok(m),
            Err(Some(err)) => return Err(err),
            Err(None) => {}
        }
        let near: Vec<_> = all
            .iter()
            .filter(|(_, m)| title(m).contains(&key))
            .collect();
        match pick(near, "holds") {
            Ok(m) => Ok(m),
            Err(Some(err)) => Err(err),
            Err(None) => bail!("no milestone '{key}' on {}", self.scope()),
        }
    }

    async fn open_issues(&self, repo: &str, milestone: u64) -> Result<Vec<Value>> {
        self.list(&format!(
            "/repos/{repo}/issues?state=open&type=issues&milestones={milestone}&limit=50"
        ))
        .await
    }

    async fn issue(&self, repo: &str, n: u64) -> Result<Value> {
        self.get(&format!("/repos/{repo}/issues/{n}")).await
    }

    async fn comments(&self, repo: &str, n: u64) -> Result<Vec<Value>> {
        self.list(&format!("/repos/{repo}/issues/{n}/comments"))
            .await
    }

    /// Whether an open issue blocks issue `n`; not when that can't be told.
    async fn blocked(&self, repo: &str, n: u64) -> bool {
        self.list(&format!("/repos/{repo}/issues/{n}/dependencies"))
            .await
            .map(|deps| deps.iter().any(|d| d["state"] == "open"))
            .unwrap_or(false)
    }

    async fn new_milestone(&self, repo: &str, title: &str, description: &str) -> Result<Value> {
        let body = json!({"title": title, "description": description});
        self.call(
            reqwest::Method::POST,
            &format!("/repos/{repo}/milestones"),
            Some(body),
        )
        .await
    }

    async fn move_issue(&self, repo: &str, n: u64, milestone: u64) -> Result<()> {
        let body = json!({"milestone": milestone});
        self.call(
            reqwest::Method::PATCH,
            &format!("/repos/{repo}/issues/{n}"),
            Some(body),
        )
        .await
        .map(drop)
    }

    async fn close_milestone(&self, repo: &str, id: u64) -> Result<()> {
        let body = json!({"state": "closed"});
        self.call(
            reqwest::Method::PATCH,
            &format!("/repos/{repo}/milestones/{id}"),
            Some(body),
        )
        .await
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(base: &str, owner: Option<&str>, name: Option<&str>) -> Option<Scope> {
        Some((base.into(), owner.map(String::from), name.map(String::from)))
    }

    #[test]
    fn reads_every_way_a_forge_or_repo_is_written() {
        let repo = scope("https://git.example.com", Some("uzcode"), Some("uzcode"));
        assert_eq!(parse_scope("git.example.com/uzcode/uzcode"), repo);
        assert_eq!(
            parse_scope("https://git.example.com/uzcode/uzcode.git"),
            repo
        );
        assert_eq!(parse_scope("https://git.example.com/uzcode/uzcode/"), repo);
        assert_eq!(parse_scope("git@git.example.com:uzcode/uzcode.git"), repo);
        assert_eq!(
            parse_scope("ssh://git@git.example.com:2222/uzcode/uzcode.git"),
            repo
        );
        assert_eq!(
            parse_scope("http://localhost:3000/a/b"),
            scope("http://localhost:3000", Some("a"), Some("b"))
        );
        // The whole forge, and one owner's repos on it.
        assert_eq!(
            parse_scope("git.example.com"),
            scope("https://git.example.com", None, None)
        );
        assert_eq!(
            parse_scope("https://git.example.com/rasanak"),
            scope("https://git.example.com", Some("rasanak"), None)
        );
        assert_eq!(parse_scope("uzcode/uzcode"), None);
        assert_eq!(parse_scope("git.example.com/a/b/c"), None);
    }

    #[test]
    fn stuck_when_three_issues_leave_the_count_where_it_was() {
        // Following began at 5; nothing to say before three issues.
        assert!(!stuck(&[5, 5, 6], 1));
        assert!(stuck(&[5, 5, 6, 5], 1));
        assert!(stuck(&[5, 6, 7, 8], 1));
        // Down by one over three issues is progress.
        assert!(!stuck(&[5, 6, 5, 4], 1));
        // After a triage at 4 counts, three more are needed.
        assert!(!stuck(&[5, 6, 7, 8, 8, 8], 4));
        assert!(stuck(&[5, 6, 7, 8, 8, 8, 8], 4));
    }

    /// Against a real forge: `UZ_DRIVE_REPO=git.example.com cargo test --lib
    /// drive::tests::live -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn live_reads_the_milestones_and_their_issues() {
        let forge = forge().expect("a forge");
        let repos = forge.repos().await.expect("repos");
        println!("repos: {}", repos.join(" "));
        let list = forge.milestones().await.expect("milestones");
        assert!(!list.is_empty(), "no open milestones on {}", forge.scope());
        let (repo, first) = &list[0];
        let id = first["id"].as_u64().unwrap();
        let (_, by_number) = forge
            .milestone(Some(repo), &id.to_string())
            .await
            .expect("by number");
        let title = by_number["title"].as_str().unwrap().to_string();
        let (found_in, by_title) = forge
            .milestone(None, &title.to_uppercase())
            .await
            .expect("by title, in any repo");
        assert_eq!((&found_in, &by_title["id"]), (repo, &json!(id)));
        let open = forge.open_issues(repo, id).await.expect("issues");
        for issue in &open {
            assert_eq!(
                issue["milestone"]["id"], id,
                "an issue of another milestone"
            );
        }
        if let Some(n) = open.first().and_then(|i| i["number"].as_u64()) {
            forge.blocked(repo, n).await;
            forge.comments(repo, n).await.expect("comments");
        }
        let prompt = suggest_prompt(true).await;
        assert!(prompt.contains(&title), "{prompt}");
        println!("{}", milestone_lines(list));
    }

    #[test]
    fn keeps_what_a_suggestion_asked_in_one_line() {
        assert_eq!(one_line("a\n  b\tc "), "a b c");
        assert_eq!(cut("héllo", 2), "h…");
    }
}

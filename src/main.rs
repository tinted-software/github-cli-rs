mod auth;
mod cli;
mod git;
mod github;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use winnow_args::Args;

use crate::cli::{AuthCommand, Cli, Command, PrCommand, PrState, RepoCommand};
use crate::git::RepoRef;
use crate::github::{DeviceAuth, GitHubClient, PullRequest};

fn main() -> ExitCode {
    let cli = Cli::parse();

    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, msg)) => {
            eprintln!("error: {msg}");
            ExitCode::from(code)
        }
    }
}

type CmdResult = Result<(), (u8, String)>;

fn err1(msg: impl Into<String>) -> (u8, String) {
    (1, msg.into())
}

fn err_auth(msg: impl Into<String>) -> (u8, String) {
    (4, msg.into())
}

fn run(cli: Cli) -> CmdResult {
    match cli.command {
        Command::Auth(auth_args) => match auth_args.command {
            AuthCommand::Token { hostname } => {
                let host = hostname.as_deref().unwrap_or("github.com");
                let token = auth::resolve_token(host).map_err(err_auth)?;
                println!("{token}");
                Ok(())
            }
            AuthCommand::Status { hostname } => {
                let host = hostname.as_deref().unwrap_or("github.com");
                let token = auth::resolve_token(host).map_err(err_auth)?;
                let client = GitHubClient::new(host, token).map_err(err1)?;
                let user = client.current_user().map_err(err1)?;
                println!("{host}\n  ✓ Logged in to {host} account {}", user.login);
                Ok(())
            }
            AuthCommand::Login {
                hostname,
                with_token,
                scopes,
            } => {
                let host = hostname.as_deref().unwrap_or("github.com");
                run_login(host, with_token, &split_csv(&scopes)).map_err(err_auth)
            }
        },
        Command::Repo(repo_args) => match repo_args.command {
            RepoCommand::View { repository, json } => {
                let spec = repository.or(cli.repo);
                let repo = resolve_repo(spec.as_deref()).map_err(err1)?;
                let client = client_for(&repo)?;
                let info = client.get_repo(&repo).map_err(err1)?;
                let json_fields = split_csv(&json);
                if !json_fields.is_empty() {
                    let out = serde_json::to_string_pretty(&info.to_gh_json(&json_fields))
                        .map_err(|e| err1(e.to_string()))?;
                    println!("{out}");
                } else {
                    println!("{}", info.full_name);
                    if let Some(desc) = &info.description
                        && !desc.is_empty()
                    {
                        println!("{desc}");
                    }
                    println!("default branch: {}", info.default_branch);
                    println!("{}", info.html_url);
                }
                Ok(())
            }
        },
        Command::Pr(pr_args) => run_pr(cli.repo, pr_args.command),
    }
}

fn run_pr(repo_flag: Option<String>, cmd: PrCommand) -> CmdResult {
    match cmd {
        PrCommand::Create {
            base,
            head,
            title,
            body,
            body_file,
            fill,
            draft,
            label,
            reviewer,
            assignee,
        } => {
            let repo = resolve_repo(repo_flag.as_deref()).map_err(err1)?;
            let client = client_for(&repo)?;

            let head = match head {
                Some(h) => h,
                None => git::current_branch().map_err(err1)?,
            };
            let base = match base {
                Some(b) => b,
                None => client.get_repo(&repo).map_err(err1)?.default_branch,
            };

            let explicit_body = read_body(body, body_file.as_deref()).map_err(err1)?;

            let (final_title, final_body) = if fill {
                let (fill_title, fill_body) = git::fill_from_commits(&base, &head).map_err(err1)?;
                (
                    title.unwrap_or(fill_title),
                    explicit_body.unwrap_or(fill_body),
                )
            } else {
                let t = title.ok_or_else(|| {
                    err1("missing --title (or pass --fill to derive title and body from commits)")
                })?;
                (t, explicit_body.unwrap_or_default())
            };

            let pr = client
                .create_pr(&repo, &final_title, &final_body, &head, &base, draft)
                .map_err(err1)?;

            client
                .add_labels(&repo, pr.number, &split_csv(&label))
                .map_err(err1)?;
            client
                .add_assignees(&repo, pr.number, &split_csv(&assignee))
                .map_err(err1)?;
            client
                .add_reviewers(&repo, pr.number, &split_csv(&reviewer))
                .map_err(err1)?;

            println!("{}", pr.html_url);
            Ok(())
        }

        PrCommand::List {
            state,
            base,
            head,
            author,
            assignee,
            label,
            draft,
            limit,
            json,
        } => {
            let repo = resolve_repo(repo_flag.as_deref()).map_err(err1)?;
            let client = client_for(&repo)?;

            let api_state = match state {
                PrState::Open => "open",
                PrState::Closed | PrState::Merged => "closed",
                PrState::All => "all",
            };

            let mut prs = client
                .list_prs(&repo, api_state, base.as_deref(), head.as_deref(), limit)
                .map_err(err1)?;

            let want_labels = split_csv(&label);
            prs.retain(|pr| {
                if state == PrState::Merged && pr.merged_at.is_none() {
                    return false;
                }
                if draft && !pr.draft {
                    return false;
                }
                if let Some(a) = &author
                    && pr.user.login != *a
                {
                    return false;
                }
                if let Some(a) = &assignee
                    && !pr.assignees.iter().any(|u| u.login == *a)
                {
                    return false;
                }
                if !want_labels.is_empty()
                    && !want_labels
                        .iter()
                        .all(|wl| pr.labels.iter().any(|l| l.name == *wl))
                {
                    return false;
                }
                true
            });
            prs.truncate(limit);

            let json_fields = split_csv(&json);
            if !json_fields.is_empty() {
                let arr: Vec<Value> = prs
                    .iter()
                    .map(|pr| pr.to_gh_json(&json_fields, None))
                    .collect();
                let out = serde_json::to_string_pretty(&arr).map_err(|e| err1(e.to_string()))?;
                println!("{out}");
            } else {
                for pr in prs {
                    let draft_tag = if pr.draft { " (DRAFT)" } else { "" };
                    println!(
                        "#{}\t{}\t{} -> {}\t{}{}",
                        pr.number,
                        pr.title,
                        pr.head.ref_name,
                        pr.base.ref_name,
                        pr.gh_state(),
                        draft_tag
                    );
                }
            }
            Ok(())
        }

        PrCommand::View {
            target,
            comments,
            json,
        } => {
            let (repo, pr) = resolve_pr_target(repo_flag.as_deref(), target.as_deref())?;
            let client = client_for(&repo)?;
            let fetched_comments = if comments || split_csv(&json).iter().any(|f| f == "comments") {
                Some(client.list_pr_comments(&repo, pr.number).map_err(err1)?)
            } else {
                None
            };

            let json_fields = split_csv(&json);
            if !json_fields.is_empty() {
                let val = pr.to_gh_json(&json_fields, fetched_comments.as_deref());
                let out = serde_json::to_string_pretty(&val).map_err(|e| err1(e.to_string()))?;
                println!("{out}");
            } else {
                println!("{} #{}", pr.title, pr.number);
                println!(
                    "{} • {} wants to merge into {} from {}",
                    pr.gh_state(),
                    pr.user.login,
                    pr.base.ref_name,
                    pr.head.ref_name
                );
                if let Some(body) = &pr.body
                    && !body.is_empty()
                {
                    println!("\n{body}");
                }
                if let Some(cs) = fetched_comments {
                    for c in cs {
                        println!(
                            "\n---\n{} ({}):\n{}",
                            c.user.login,
                            c.created_at,
                            c.body.unwrap_or_default()
                        );
                    }
                }
                println!("\nView this pull request on GitHub: {}", pr.html_url);
            }
            Ok(())
        }

        PrCommand::Edit {
            target,
            base,
            title,
            body,
            body_file,
            add_label,
            remove_label,
            add_reviewer,
            remove_reviewer,
            add_assignee,
            remove_assignee,
        } => {
            let (repo, pr) = resolve_pr_target(repo_flag.as_deref(), target.as_deref())?;
            let client = client_for(&repo)?;
            let new_body = read_body(body, body_file.as_deref()).map_err(err1)?;

            let updated = if title.is_some() || new_body.is_some() || base.is_some() {
                client
                    .update_pr(
                        &repo,
                        pr.number,
                        title.as_deref(),
                        new_body.as_deref(),
                        base.as_deref(),
                        None,
                    )
                    .map_err(err1)?
            } else {
                pr
            };

            client
                .add_labels(&repo, updated.number, &split_csv(&add_label))
                .map_err(err1)?;
            for l in split_csv(&remove_label) {
                client
                    .remove_label(&repo, updated.number, &l)
                    .map_err(err1)?;
            }
            client
                .add_assignees(&repo, updated.number, &split_csv(&add_assignee))
                .map_err(err1)?;
            client
                .remove_assignees(&repo, updated.number, &split_csv(&remove_assignee))
                .map_err(err1)?;
            client
                .add_reviewers(&repo, updated.number, &split_csv(&add_reviewer))
                .map_err(err1)?;
            client
                .remove_reviewers(&repo, updated.number, &split_csv(&remove_reviewer))
                .map_err(err1)?;

            println!("{}", updated.html_url);
            Ok(())
        }

        PrCommand::Ready { target, undo } => {
            let (repo, pr) = resolve_pr_target(repo_flag.as_deref(), target.as_deref())?;
            let client = client_for(&repo)?;
            client.set_ready(&pr.node_id, undo).map_err(err1)?;
            if undo {
                println!("✓ Pull request #{} converted to \"draft\"", pr.number);
            } else {
                println!(
                    "✓ Pull request #{} is marked as \"ready for review\"",
                    pr.number
                );
            }
            Ok(())
        }

        PrCommand::Merge {
            target,
            merge,
            squash,
            rebase,
            delete_branch,
            subject,
            body,
            body_file,
            auto,
        } => {
            let mode_count = u8::from(merge) + u8::from(squash) + u8::from(rebase);
            if mode_count > 1 {
                return Err(err1(
                    "only one of --merge, --squash, or --rebase may be specified",
                ));
            }
            let method = if squash {
                "squash"
            } else if rebase {
                "rebase"
            } else {
                "merge"
            };

            let (repo, pr) = resolve_pr_target(repo_flag.as_deref(), target.as_deref())?;
            let client = client_for(&repo)?;
            let commit_body = read_body(body, body_file.as_deref()).map_err(err1)?;

            if auto {
                client
                    .enable_auto_merge(
                        &pr.node_id,
                        method,
                        subject.as_deref(),
                        commit_body.as_deref(),
                    )
                    .map_err(err1)?;
                println!(
                    "✓ Pull request #{} will be automatically merged via {method}",
                    pr.number
                );
            } else {
                client
                    .merge_pr(
                        &repo,
                        pr.number,
                        method,
                        subject.as_deref(),
                        commit_body.as_deref(),
                    )
                    .map_err(err1)?;
                println!("✓ Merged pull request #{} ({})", pr.number, pr.title);
                if delete_branch {
                    client
                        .delete_remote_branch(&repo, &pr.head.ref_name)
                        .map_err(err1)?;
                    git::delete_local_branch(&pr.head.ref_name, &pr.base.ref_name);
                    println!("✓ Deleted branch {}", pr.head.ref_name);
                }
            }
            Ok(())
        }

        PrCommand::Close {
            target,
            comment,
            delete_branch,
        } => {
            let (repo, pr) = resolve_pr_target(repo_flag.as_deref(), target.as_deref())?;
            let client = client_for(&repo)?;
            if let Some(c) = comment {
                client.add_comment(&repo, pr.number, &c).map_err(err1)?;
            }
            client
                .update_pr(&repo, pr.number, None, None, None, Some("closed"))
                .map_err(err1)?;
            println!("✓ Closed pull request #{} ({})", pr.number, pr.title);
            if delete_branch {
                client
                    .delete_remote_branch(&repo, &pr.head.ref_name)
                    .map_err(err1)?;
                git::delete_local_branch(&pr.head.ref_name, &pr.base.ref_name);
                println!("✓ Deleted branch {}", pr.head.ref_name);
            }
            Ok(())
        }
    }
}

fn run_login(host: &str, with_token: bool, scopes: &[String]) -> Result<(), String> {
    let token = if with_token {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("failed reading stdin: {e}"))?;
        let tok = buf.trim().to_string();
        if tok.is_empty() {
            return Err("no token provided on stdin".to_string());
        }
        tok
    } else {
        let client_id = auth::oauth_client_id()?;
        let scope_list: Vec<&str> = if scopes.is_empty() {
            vec!["repo", "read:org", "gist", "workflow"]
        } else {
            scopes.iter().map(String::as_str).collect()
        };
        let client = GitHubClient::new(host, String::new())?;
        let code = client.start_device_flow(&client_id, &scope_list.join(" "))?;
        let sep = if code.verification_uri.contains('?') {
            '&'
        } else {
            '?'
        };
        eprintln!(
            "! First copy your one-time code: {}\nThen open this URL in your browser:\n  {}{sep}user_code={}",
            code.user_code,
            code.verification_uri,
            url_encode(&code.user_code)
        );
        let deadline = Instant::now() + Duration::from_secs(code.expires_in);
        let mut interval = code.interval.max(1);
        loop {
            if Instant::now() >= deadline {
                return Err("one-time code expired before authorization".to_string());
            }
            thread::sleep(Duration::from_secs(interval));
            match client.poll_device_token(&client_id, &code.device_code)? {
                DeviceAuth::Token(tok) => break tok,
                DeviceAuth::Pending => {}
                DeviceAuth::SlowDown => interval += 5,
            }
        }
    };

    let client = GitHubClient::new(host, token.clone())?;
    let user = client.current_user()?;
    let path = auth::store_token(host, &user.login, &token)?;
    println!("✓ Logged in as {}", user.login);
    println!("  credentials saved to {}", path.display());
    Ok(())
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn client_for(repo: &RepoRef) -> Result<GitHubClient, (u8, String)> {
    let token = auth::resolve_token(&repo.host).map_err(err_auth)?;
    GitHubClient::new(&repo.host, token).map_err(err1)
}

fn resolve_repo(spec: Option<&str>) -> Result<RepoRef, String> {
    match spec {
        Some(s) => RepoRef::parse(s),
        None => git::detect_repo(),
    }
}

/// Resolves `[<number> | <url> | <branch>]` or defaults to the current git branch.
fn resolve_pr_target(
    repo_flag: Option<&str>,
    target: Option<&str>,
) -> Result<(RepoRef, PullRequest), (u8, String)> {
    if let Some(t) = target {
        if let Some((repo, num)) = parse_pr_url(t) {
            let client = client_for(&repo)?;
            let pr = client.get_pr(&repo, num).map_err(err1)?;
            return Ok((repo, pr));
        }
        let repo = resolve_repo(repo_flag).map_err(err1)?;
        let client = client_for(&repo)?;
        if let Ok(num) = t.trim_start_matches('#').parse::<u64>() {
            let pr = client.get_pr(&repo, num).map_err(err1)?;
            return Ok((repo, pr));
        }
        return find_pr_by_branch(&client, &repo, t).map(|pr| (repo, pr));
    }

    let repo = resolve_repo(repo_flag).map_err(err1)?;
    let client = client_for(&repo)?;
    let branch = git::current_branch().map_err(err1)?;
    find_pr_by_branch(&client, &repo, &branch).map(|pr| (repo, pr))
}

fn find_pr_by_branch(
    client: &GitHubClient,
    repo: &RepoRef,
    branch: &str,
) -> Result<PullRequest, (u8, String)> {
    let open = client
        .list_prs(repo, "open", None, Some(branch), 5)
        .map_err(err1)?;
    if let Some(pr) = open.into_iter().next() {
        return Ok(pr);
    }
    let any = client
        .list_prs(repo, "all", None, Some(branch), 5)
        .map_err(err1)?;
    any.into_iter()
        .next()
        .ok_or_else(|| err1(format!("no pull requests found for branch {branch:?}")))
}

fn parse_pr_url(s: &str) -> Option<(RepoRef, u64)> {
    let after_scheme = s.trim().split_once("://")?.1;
    let (host, path) = after_scheme.split_once('/')?;
    let segs: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if segs.len() >= 4 && segs[2] == "pull" {
        let number = segs[3].parse::<u64>().ok()?;
        let repo = RepoRef {
            host: host.to_string(),
            owner: segs[0].to_string(),
            name: segs[1].to_string(),
        };
        return Some((repo, number));
    }
    None
}

fn read_body(body: Option<String>, body_file: Option<&Path>) -> Result<Option<String>, String> {
    if let Some(path) = body_file {
        if path == Path::new("-") {
            let mut buf = String::new();
            io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| format!("failed reading stdin: {e}"))?;
            return Ok(Some(buf));
        }
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed reading {}: {e}", path.display()))?;
        return Ok(Some(text));
    }
    Ok(body)
}

fn split_csv(items: &[String]) -> Vec<String> {
    items
        .iter()
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

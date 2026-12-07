use std::process::Command;

#[derive(Debug, Clone)]
pub struct RepoRef {
    pub host: String,
    pub owner: String,
    pub name: String,
}

impl RepoRef {
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    pub fn parse(spec: &str) -> Result<Self, String> {
        let spec = spec.trim().trim_end_matches(".git");
        let parts: Vec<&str> = spec.split('/').filter(|s| !s.is_empty()).collect();
        match parts.as_slice() {
            [owner, name] => Ok(Self {
                host: "github.com".to_string(),
                owner: (*owner).to_string(),
                name: (*name).to_string(),
            }),
            [host, owner, name] => Ok(Self {
                host: (*host).to_string(),
                owner: (*owner).to_string(),
                name: (*name).to_string(),
            }),
            _ => Err(format!(
                "invalid repository {spec:?}; expected [HOST/]OWNER/REPO"
            )),
        }
    }
}

fn run_git(args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .output()
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git {} failed", args.join(" "))
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn current_branch() -> Result<String, String> {
    run_git(&["symbolic-ref", "--quiet", "--short", "HEAD"])
        .map_err(|_| "HEAD is detached; specify --head or check out a branch".to_string())
}

pub fn detect_repo() -> Result<RepoRef, String> {
    for remote in ["upstream", "origin"] {
        if let Ok(url) = run_git(&["remote", "get-url", remote])
            && let Some(repo) = parse_remote_url(&url)
        {
            return Ok(repo);
        }
    }
    if let Ok(remotes) = run_git(&["remote"]) {
        for remote in remotes.lines().map(str::trim).filter(|r| !r.is_empty()) {
            if let Ok(url) = run_git(&["remote", "get-url", remote])
                && let Some(repo) = parse_remote_url(&url)
            {
                return Ok(repo);
            }
        }
    }
    Err("could not determine GitHub repository from git remotes; pass -R OWNER/REPO".to_string())
}

pub fn parse_remote_url(url: &str) -> Option<RepoRef> {
    let url = url.trim().trim_end_matches('/');
    // SCP-like SSH: git@github.com:owner/repo.git
    if let Some((left, right)) = url.split_once(':')
        && !left.contains("://")
    {
        let host = left.split('@').next_back()?;
        let path = right.trim_end_matches(".git");
        let (owner, name) = path.split_once('/')?;
        if !owner.is_empty() && !name.is_empty() && !name.contains('/') {
            return Some(RepoRef {
                host: host.to_string(),
                owner: owner.to_string(),
                name: name.to_string(),
            });
        }
    }

    // URL form: https://github.com/owner/repo.git or ssh://git@github.com/owner/repo.git
    let after_scheme = url.split_once("://")?.1;
    let (authority, path) = after_scheme.split_once('/')?;
    let host_port = authority.split('@').next_back()?;
    let host = host_port.split(':').next()?;
    let path = path.trim_end_matches(".git");
    let (owner, name) = path.split_once('/')?;
    if !owner.is_empty() && !name.is_empty() {
        return Some(RepoRef {
            host: host.to_string(),
            owner: owner.to_string(),
            name: name.split('/').next()?.to_string(),
        });
    }
    None
}

/// Extract `(title, body)` for `gh pr create --fill` from commits in `base..head`.
pub fn fill_from_commits(base: &str, head: &str) -> Result<(String, String), String> {
    let head_ref = head.split(':').next_back().unwrap_or(head);
    let range_local = format!("{base}..{head_ref}");
    let range_origin = format!("origin/{base}..{head_ref}");

    let raw = run_git(&["log", "--reverse", "--format=%s%x1f%b%x1e", &range_local])
        .or_else(|_| run_git(&["log", "--reverse", "--format=%s%x1f%b%x1e", &range_origin]))?;

    let commits: Vec<(String, String)> = raw
        .split('\x1e')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|entry| {
            let (subj, body) = entry.split_once('\x1f').unwrap_or((entry, ""));
            (subj.trim().to_string(), body.trim().to_string())
        })
        .collect();

    if commits.is_empty() {
        return Err(format!(
            "no commits between {base} and {head_ref} to --fill from"
        ));
    }

    if commits.len() == 1 {
        return Ok(commits.into_iter().next().unwrap());
    }

    let title = humanize_branch(head_ref);
    let mut body = String::new();
    for (subj, cbody) in commits {
        body.push_str(&format!("- {subj}\n"));
        if !cbody.is_empty() {
            for line in cbody.lines() {
                body.push_str(&format!("  {line}\n"));
            }
        }
    }
    Ok((title, body.trim_end().to_string()))
}

fn humanize_branch(branch: &str) -> String {
    let leaf = branch.rsplit('/').next().unwrap_or(branch);
    let spaced = leaf.replace(['-', '_'], " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
        None => leaf.to_string(),
    }
}

pub fn delete_local_branch(branch: &str, fallback_base: &str) {
    if let Ok(cur) = current_branch()
        && cur == branch
    {
        let _ = run_git(&["checkout", fallback_base]);
    }
    let _ = run_git(&["branch", "-D", branch]);
}

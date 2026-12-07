use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

/// OAuth app client id used for the device flow; `gh auth login` ships its own.
/// Set GH_OAUTH_CLIENT_ID (or GITHUB_OAUTH_CLIENT_ID) to use your own OAuth app.
pub fn oauth_client_id() -> Result<String, String> {
    for var in ["GH_OAUTH_CLIENT_ID", "GITHUB_OAUTH_CLIENT_ID"] {
        if let Ok(id) = env::var(var)
            && !id.trim().is_empty()
        {
            return Ok(id.trim().to_string());
        }
    }

    Ok("178c6fc778ccc68e1d6a".to_string())
}

pub fn resolve_token(host: &str) -> Result<String, String> {
    if host == "github.com" {
        if let Ok(tok) = env::var("GH_TOKEN")
            && !tok.trim().is_empty()
        {
            return Ok(tok.trim().to_string());
        }
        if let Ok(tok) = env::var("GITHUB_TOKEN")
            && !tok.trim().is_empty()
        {
            return Ok(tok.trim().to_string());
        }
    } else if let Ok(tok) = env::var("GH_ENTERPRISE_TOKEN")
        && !tok.trim().is_empty()
    {
        return Ok(tok.trim().to_string());
    }

    for path in candidate_hosts_files() {
        if let Ok(contents) = fs::read_to_string(&path)
            && let Some(tok) = parse_hosts_yml_token(&contents, host)
        {
            return Ok(tok);
        }
    }

    Err(format!(
        "no authentication token found for {host}; set GH_TOKEN/GITHUB_TOKEN or log in with `gh auth login`"
    ))
}

/// The gh config directory, honoring GH_CONFIG_DIR and XDG_CONFIG_HOME.
pub fn config_dir() -> PathBuf {
    if let Ok(dir) = env::var("GH_CONFIG_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("gh");
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("gh");
    }
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home).join(".config").join("gh");
    }
    PathBuf::from(".config").join("gh")
}

fn candidate_hosts_files() -> Vec<PathBuf> {
    let mut paths = vec![config_dir().join("hosts.yml")];
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        paths.push(PathBuf::from(xdg).join("gh").join("hosts.yml"));
    }
    if let Ok(home) = env::var("HOME") {
        let home = PathBuf::from(home);
        paths.push(home.join(".config").join("gh").join("hosts.yml"));
        #[cfg(target_os = "macos")]
        paths.push(
            home.join("Library")
                .join("Application Support")
                .join("gh")
                .join("hosts.yml"),
        );
    }
    paths.dedup();
    paths
}

/// Stores a token for `host` in hosts.yml the way `gh auth login` does.
pub fn store_token(host: &str, user: &str, token: &str) -> Result<PathBuf, String> {
    let dir = config_dir();
    fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create config directory {}: {e}", dir.display()))?;
    let path = dir.join("hosts.yml");
    let contents = match fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("failed to read {}: {e}", path.display())),
    };
    let updated = upsert_host_entry(&contents, host, user, token);
    fs::write(&path, &updated).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    Ok(path)
}

/// Replaces the `<host>:` block of a flat two-level hosts.yml, keeping other hosts.
fn upsert_host_entry(contents: &str, host: &str, user: &str, token: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for raw_line in contents.lines() {
        let trimmed = raw_line.trim();
        let indent = raw_line.len() - raw_line.trim_start().len();
        if !trimmed.is_empty() && !trimmed.starts_with('#') && indent == 0 {
            let key = trimmed
                .trim_end_matches(':')
                .trim_matches('"')
                .trim_matches('\'');
            skipping = key == host;
            if skipping {
                continue;
            }
        }
        if !skipping {
            out.push_str(raw_line);
            out.push('\n');
        }
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!(
        "{host}:\n    user: {user}\n    oauth_token: {token}\n    git_protocol: https\n"
    ));
    out
}

/// Minimal parser for `gh`'s `hosts.yml` (`<host>:\n  oauth_token: <tok>`).
fn parse_hosts_yml_token(contents: &str, target_host: &str) -> Option<String> {
    let mut in_target_host = false;
    for raw_line in contents.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();
        if indent == 0 {
            let key = trimmed
                .trim_end_matches(':')
                .trim_matches('"')
                .trim_matches('\'');
            in_target_host = key == target_host;
            continue;
        }
        if in_target_host && let Some(rest) = trimmed.strip_prefix("oauth_token:") {
            let tok = rest.trim().trim_matches('"').trim_matches('\'');
            if !tok.is_empty() {
                return Some(tok.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::upsert_host_entry;

    #[test]
    fn replaces_only_the_target_host() {
        let existing = "example.com:\n    oauth_token: old\n\ngithub.com:\n    user: octocat\n    oauth_token: stale\n    git_protocol: ssh\n";
        let out = upsert_host_entry(existing, "github.com", "newuser", "fresh");
        assert!(out.starts_with("example.com:\n    oauth_token: old\n"));
        assert!(out.contains("github.com:\n    user: newuser\n    oauth_token: fresh\n"));
        assert!(!out.contains("stale"));
        assert!(!out.contains("ssh"));
        assert_eq!(out.matches("github.com:").count(), 1);
    }

    #[test]
    fn creates_entry_in_empty_file() {
        assert_eq!(
            upsert_host_entry("", "github.com", "octocat", "tok"),
            "github.com:\n    user: octocat\n    oauth_token: tok\n    git_protocol: https\n"
        );
    }
}

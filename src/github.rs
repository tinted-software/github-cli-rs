use crate::git::RepoRef;
use reqwest::Method;
use reqwest::blocking::{Client, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub struct GitHubClient {
    http: Client,
    token: String,
    rest_base: String,
    graphql_url: String,
    web_base: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct User {
    pub login: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Label {
    pub name: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct GitRef {
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub sha: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct PullRequest {
    pub number: u64,
    pub node_id: String,
    pub title: String,
    pub body: Option<String>,
    pub html_url: String,
    pub state: String,
    #[serde(default)]
    pub draft: bool,
    pub user: User,
    #[serde(default)]
    pub assignees: Vec<User>,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub requested_reviewers: Vec<User>,
    pub head: GitRef,
    pub base: GitRef,
    pub created_at: String,
    pub updated_at: String,
    pub merged_at: Option<String>,
    pub closed_at: Option<String>,
    pub mergeable: Option<bool>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct IssueComment {
    pub user: User,
    pub body: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Repository {
    pub name: String,
    pub full_name: String,
    pub default_branch: String,
    pub html_url: String,
    pub description: Option<String>,
    pub private: bool,
}

#[derive(Debug, Deserialize, Clone)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Deserialize)]
struct DeviceTokenResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

pub enum DeviceAuth {
    Token(String),
    Pending,
    SlowDown,
}

impl GitHubClient {
    pub fn new(host: &str, token: String) -> Result<Self, String> {
        let http = Client::builder()
            .user_agent("gh-rs/0.1")
            .build()
            .map_err(|e| format!("failed to build HTTP client: {e}"))?;

        let (rest_base, graphql_url, web_base) = if host == "github.com" {
            (
                "https://api.github.com".to_string(),
                "https://api.github.com/graphql".to_string(),
                "https://github.com".to_string(),
            )
        } else {
            (
                format!("https://{host}/api/v3"),
                format!("https://{host}/api/graphql"),
                format!("https://{host}"),
            )
        };

        Ok(Self {
            http,
            token,
            rest_base,
            graphql_url,
            web_base,
        })
    }

    fn request(&self, method: Method, path: &str) -> reqwest::blocking::RequestBuilder {
        let url = if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else {
            format!("{}{}", self.rest_base, path)
        };
        self.http
            .request(method, url)
            .bearer_auth(&self.token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    fn parse_response<T: for<'de> Deserialize<'de>>(resp: Response) -> Result<T, String> {
        let status = resp.status();
        let text = resp
            .text()
            .map_err(|e| format!("failed reading response body: {e}"))?;
        if !status.is_success() {
            return Err(format_api_error(status.as_u16(), &text));
        }
        serde_json::from_str(&text)
            .map_err(|e| format!("failed to parse GitHub API JSON: {e}\nbody: {text}"))
    }

    fn expect_success(resp: Response) -> Result<(), String> {
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let text = resp.text().unwrap_or_default();
        Err(format_api_error(status.as_u16(), &text))
    }

    pub fn graphql(&self, query: &str, variables: Value) -> Result<Value, String> {
        let resp = self
            .http
            .post(&self.graphql_url)
            .bearer_auth(&self.token)
            .header("Accept", "application/vnd.github+json")
            .json(&json!({ "query": query, "variables": variables }))
            .send()
            .map_err(|e| format!("GraphQL request failed: {e}"))?;
        let val: Value = Self::parse_response(resp)?;
        if let Some(errs) = val.get("errors").and_then(|v| v.as_array())
            && !errs.is_empty()
        {
            let msg = errs
                .iter()
                .filter_map(|e| e.get("message").and_then(|m| m.as_str()))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("GraphQL error: {msg}"));
        }
        Ok(val)
    }

    pub fn current_user(&self) -> Result<User, String> {
        let resp = self
            .request(Method::GET, "/user")
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::parse_response(resp)
    }

    /// Starts GitHub's OAuth device flow; the caller shows `user_code` and polls.
    pub fn start_device_flow(&self, client_id: &str, scopes: &str) -> Result<DeviceCode, String> {
        let url = format!("{}/login/device/code", self.web_base);
        let resp = self
            .http
            .post(&url)
            .header("Accept", "application/json")
            .form(&[("client_id", client_id), ("scope", scopes)])
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::parse_response(resp)
    }

    /// Polls once for the device-flow token; callers sleep `interval` between polls.
    pub fn poll_device_token(
        &self,
        client_id: &str,
        device_code: &str,
    ) -> Result<DeviceAuth, String> {
        let url = format!("{}/login/oauth/access_token", self.web_base);
        let resp = self
            .http
            .post(&url)
            .header("Accept", "application/json")
            .form(&[
                ("client_id", client_id),
                ("device_code", device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ])
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        let parsed: DeviceTokenResponse = Self::parse_response(resp)?;
        if let Some(token) = parsed.access_token {
            return Ok(DeviceAuth::Token(token));
        }
        match parsed.error.as_deref() {
            Some("authorization_pending") => Ok(DeviceAuth::Pending),
            Some("slow_down") => Ok(DeviceAuth::SlowDown),
            Some(err) => Err(format!(
                "device authentication failed: {}",
                parsed.error_description.unwrap_or_else(|| err.to_string())
            )),
            None => Err("device authentication failed: no token or error in response".into()),
        }
    }

    pub fn get_repo(&self, repo: &RepoRef) -> Result<Repository, String> {
        let path = format!("/repos/{}/{}", repo.owner, repo.name);
        let resp = self
            .request(Method::GET, &path)
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::parse_response(resp)
    }

    pub fn create_pr(
        &self,
        repo: &RepoRef,
        title: &str,
        body: &str,
        head: &str,
        base: &str,
        draft: bool,
    ) -> Result<PullRequest, String> {
        #[derive(Serialize)]
        struct Body<'a> {
            title: &'a str,
            body: &'a str,
            head: &'a str,
            base: &'a str,
            draft: bool,
        }
        let path = format!("/repos/{}/{}/pulls", repo.owner, repo.name);
        let resp = self
            .request(Method::POST, &path)
            .json(&Body {
                title,
                body,
                head,
                base,
                draft,
            })
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::parse_response(resp)
    }

    pub fn list_prs(
        &self,
        repo: &RepoRef,
        state: &str,
        base: Option<&str>,
        head: Option<&str>,
        per_page: usize,
    ) -> Result<Vec<PullRequest>, String> {
        let path = format!("/repos/{}/{}/pulls", repo.owner, repo.name);
        let mut query: Vec<(&str, String)> = vec![
            ("state", state.to_string()),
            ("per_page", per_page.min(100).to_string()),
        ];
        if let Some(b) = base {
            query.push(("base", b.to_string()));
        }
        if let Some(h) = head {
            let qualified = if h.contains(':') {
                h.to_string()
            } else {
                format!("{}:{h}", repo.owner)
            };
            query.push(("head", qualified));
        }
        let resp = self
            .request(Method::GET, &path)
            .query(&query)
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::parse_response(resp)
    }

    pub fn get_pr(&self, repo: &RepoRef, number: u64) -> Result<PullRequest, String> {
        let path = format!("/repos/{}/{}/pulls/{number}", repo.owner, repo.name);
        let resp = self
            .request(Method::GET, &path)
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::parse_response(resp)
    }

    pub fn list_pr_comments(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> Result<Vec<IssueComment>, String> {
        let path = format!(
            "/repos/{}/{}/issues/{number}/comments",
            repo.owner, repo.name
        );
        let resp = self
            .request(Method::GET, &path)
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::parse_response(resp)
    }

    pub fn update_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        title: Option<&str>,
        body: Option<&str>,
        base: Option<&str>,
        state: Option<&str>,
    ) -> Result<PullRequest, String> {
        let mut payload = Map::new();
        if let Some(t) = title {
            payload.insert("title".to_string(), json!(t));
        }
        if let Some(b) = body {
            payload.insert("body".to_string(), json!(b));
        }
        if let Some(base) = base {
            payload.insert("base".to_string(), json!(base));
        }
        if let Some(s) = state {
            payload.insert("state".to_string(), json!(s));
        }
        let path = format!("/repos/{}/{}/pulls/{number}", repo.owner, repo.name);
        let resp = self
            .request(Method::PATCH, &path)
            .json(&payload)
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::parse_response(resp)
    }

    pub fn add_labels(&self, repo: &RepoRef, number: u64, labels: &[String]) -> Result<(), String> {
        if labels.is_empty() {
            return Ok(());
        }
        let path = format!("/repos/{}/{}/issues/{number}/labels", repo.owner, repo.name);
        let resp = self
            .request(Method::POST, &path)
            .json(&json!({ "labels": labels }))
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::expect_success(resp)
    }

    pub fn remove_label(&self, repo: &RepoRef, number: u64, label: &str) -> Result<(), String> {
        let path = format!(
            "/repos/{}/{}/issues/{number}/labels/{label}",
            repo.owner, repo.name
        );
        let resp = self
            .request(Method::DELETE, &path)
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        if resp.status().as_u16() == 404 {
            return Ok(());
        }
        Self::expect_success(resp)
    }

    pub fn add_assignees(
        &self,
        repo: &RepoRef,
        number: u64,
        assignees: &[String],
    ) -> Result<(), String> {
        if assignees.is_empty() {
            return Ok(());
        }
        let resolved = self.resolve_me(assignees)?;
        let path = format!(
            "/repos/{}/{}/issues/{number}/assignees",
            repo.owner, repo.name
        );
        let resp = self
            .request(Method::POST, &path)
            .json(&json!({ "assignees": resolved }))
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::expect_success(resp)
    }

    pub fn remove_assignees(
        &self,
        repo: &RepoRef,
        number: u64,
        assignees: &[String],
    ) -> Result<(), String> {
        if assignees.is_empty() {
            return Ok(());
        }
        let resolved = self.resolve_me(assignees)?;
        let path = format!(
            "/repos/{}/{}/issues/{number}/assignees",
            repo.owner, repo.name
        );
        let resp = self
            .request(Method::DELETE, &path)
            .json(&json!({ "assignees": resolved }))
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::expect_success(resp)
    }

    pub fn add_reviewers(
        &self,
        repo: &RepoRef,
        number: u64,
        reviewers: &[String],
    ) -> Result<(), String> {
        if reviewers.is_empty() {
            return Ok(());
        }
        let path = format!(
            "/repos/{}/{}/pulls/{number}/requested_reviewers",
            repo.owner, repo.name
        );
        let resp = self
            .request(Method::POST, &path)
            .json(&json!({ "reviewers": reviewers }))
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::expect_success(resp)
    }

    pub fn remove_reviewers(
        &self,
        repo: &RepoRef,
        number: u64,
        reviewers: &[String],
    ) -> Result<(), String> {
        if reviewers.is_empty() {
            return Ok(());
        }
        let path = format!(
            "/repos/{}/{}/pulls/{number}/requested_reviewers",
            repo.owner, repo.name
        );
        let resp = self
            .request(Method::DELETE, &path)
            .json(&json!({ "reviewers": reviewers }))
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::expect_success(resp)
    }

    pub fn add_comment(&self, repo: &RepoRef, number: u64, body: &str) -> Result<(), String> {
        let path = format!(
            "/repos/{}/{}/issues/{number}/comments",
            repo.owner, repo.name
        );
        let resp = self
            .request(Method::POST, &path)
            .json(&json!({ "body": body }))
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::expect_success(resp)
    }

    pub fn set_ready(&self, node_id: &str, undo: bool) -> Result<(), String> {
        let mutation = if undo {
            r#"mutation($id: ID!) {
                convertPullRequestToDraft(input: { pullRequestId: $id }) {
                    pullRequest { isDraft }
                }
            }"#
        } else {
            r#"mutation($id: ID!) {
                markPullRequestReadyForReview(input: { pullRequestId: $id }) {
                    pullRequest { isDraft }
                }
            }"#
        };
        self.graphql(mutation, json!({ "id": node_id }))?;
        Ok(())
    }

    pub fn merge_pr(
        &self,
        repo: &RepoRef,
        number: u64,
        method: &str,
        commit_title: Option<&str>,
        commit_message: Option<&str>,
    ) -> Result<(), String> {
        let mut payload = Map::new();
        payload.insert("merge_method".to_string(), json!(method));
        if let Some(t) = commit_title {
            payload.insert("commit_title".to_string(), json!(t));
        }
        if let Some(m) = commit_message {
            payload.insert("commit_message".to_string(), json!(m));
        }
        let path = format!("/repos/{}/{}/pulls/{number}/merge", repo.owner, repo.name);
        let resp = self
            .request(Method::PUT, &path)
            .json(&payload)
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        Self::expect_success(resp)
    }

    pub fn enable_auto_merge(
        &self,
        node_id: &str,
        method: &str,
        commit_headline: Option<&str>,
        commit_body: Option<&str>,
    ) -> Result<(), String> {
        let gql_method = match method {
            "squash" => "SQUASH",
            "rebase" => "REBASE",
            _ => "MERGE",
        };
        let mutation = r#"mutation(
            $id: ID!,
            $mergeMethod: PullRequestMergeMethod!,
            $commitHeadline: String,
            $commitBody: String
        ) {
            enablePullRequestAutoMerge(input: {
                pullRequestId: $id,
                mergeMethod: $mergeMethod,
                commitHeadline: $commitHeadline,
                commitBody: $commitBody
            }) {
                pullRequest { autoMergeRequest { enabledAt } }
            }
        }"#;
        self.graphql(
            mutation,
            json!({
                "id": node_id,
                "mergeMethod": gql_method,
                "commitHeadline": commit_headline,
                "commitBody": commit_body,
            }),
        )?;
        Ok(())
    }

    pub fn delete_remote_branch(&self, repo: &RepoRef, branch: &str) -> Result<(), String> {
        let path = format!(
            "/repos/{}/{}/git/refs/heads/{branch}",
            repo.owner, repo.name
        );
        let resp = self
            .request(Method::DELETE, &path)
            .send()
            .map_err(|e| format!("request failed: {e}"))?;
        let code = resp.status().as_u16();
        if code == 404 || code == 422 {
            return Ok(());
        }
        Self::expect_success(resp)
    }

    fn resolve_me(&self, users: &[String]) -> Result<Vec<String>, String> {
        let mut me: Option<String> = None;
        let mut out = Vec::with_capacity(users.len());
        for u in users {
            if u == "@me" {
                if me.is_none() {
                    me = Some(self.current_user()?.login);
                }
                out.push(me.clone().unwrap());
            } else {
                out.push(u.clone());
            }
        }
        Ok(out)
    }
}

fn format_api_error(status: u16, body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body)
        && let Some(msg) = v.get("message").and_then(|m| m.as_str())
    {
        if let Some(errors) = v.get("errors").and_then(|e| e.as_array()) {
            let details: Vec<String> = errors
                .iter()
                .filter_map(|e| {
                    e.get("message")
                        .and_then(|m| m.as_str())
                        .map(str::to_string)
                        .or_else(|| Some(e.to_string()))
                })
                .collect();
            if !details.is_empty() {
                return format!("GitHub API {status}: {msg} ({})", details.join("; "));
            }
        }
        return format!("GitHub API {status}: {msg}");
    }
    format!("GitHub API {status}: {body}")
}

impl PullRequest {
    pub fn gh_state(&self) -> &'static str {
        if self.merged_at.is_some() {
            "MERGED"
        } else if self.state == "closed" {
            "CLOSED"
        } else {
            "OPEN"
        }
    }

    pub fn to_gh_json(&self, fields: &[String], comments: Option<&[IssueComment]>) -> Value {
        let mut obj = Map::new();
        for f in fields {
            match f.as_str() {
                "number" => {
                    obj.insert(f.clone(), json!(self.number));
                }
                "title" => {
                    obj.insert(f.clone(), json!(self.title));
                }
                "body" => {
                    obj.insert(f.clone(), json!(self.body.clone().unwrap_or_default()));
                }
                "url" => {
                    obj.insert(f.clone(), json!(self.html_url));
                }
                "state" => {
                    obj.insert(f.clone(), json!(self.gh_state()));
                }
                "isDraft" => {
                    obj.insert(f.clone(), json!(self.draft));
                }
                "headRefName" => {
                    obj.insert(f.clone(), json!(self.head.ref_name));
                }
                "headRefOid" => {
                    obj.insert(f.clone(), json!(self.head.sha));
                }
                "baseRefName" => {
                    obj.insert(f.clone(), json!(self.base.ref_name));
                }
                "author" => {
                    obj.insert(f.clone(), json!({ "login": self.user.login }));
                }
                "assignees" => {
                    let v: Vec<Value> = self
                        .assignees
                        .iter()
                        .map(|u| json!({ "login": u.login }))
                        .collect();
                    obj.insert(f.clone(), json!(v));
                }
                "labels" => {
                    let v: Vec<Value> = self
                        .labels
                        .iter()
                        .map(|l| json!({ "name": l.name }))
                        .collect();
                    obj.insert(f.clone(), json!(v));
                }
                "reviewRequests" => {
                    let v: Vec<Value> = self
                        .requested_reviewers
                        .iter()
                        .map(|u| json!({ "login": u.login }))
                        .collect();
                    obj.insert(f.clone(), json!(v));
                }
                "createdAt" => {
                    obj.insert(f.clone(), json!(self.created_at));
                }
                "updatedAt" => {
                    obj.insert(f.clone(), json!(self.updated_at));
                }
                "mergedAt" => {
                    obj.insert(f.clone(), json!(self.merged_at));
                }
                "closedAt" => {
                    obj.insert(f.clone(), json!(self.closed_at));
                }
                "mergeable" => {
                    let m = match self.mergeable {
                        Some(true) => "MERGEABLE",
                        Some(false) => "CONFLICTING",
                        None => "UNKNOWN",
                    };
                    obj.insert(f.clone(), json!(m));
                }
                "comments" => {
                    let v: Vec<Value> = comments
                        .unwrap_or(&[])
                        .iter()
                        .map(|c| {
                            json!({
                                "author": { "login": c.user.login },
                                "body": c.body.clone().unwrap_or_default(),
                                "createdAt": c.created_at,
                            })
                        })
                        .collect();
                    obj.insert(f.clone(), json!(v));
                }
                _ => {}
            }
        }
        Value::Object(obj)
    }
}

impl Repository {
    pub fn to_gh_json(&self, fields: &[String]) -> Value {
        let mut obj = Map::new();
        for f in fields {
            match f.as_str() {
                "name" => {
                    obj.insert(f.clone(), json!(self.name));
                }
                "nameWithOwner" => {
                    obj.insert(f.clone(), json!(self.full_name));
                }
                "defaultBranchRef" => {
                    obj.insert(f.clone(), json!({ "name": self.default_branch }));
                }
                "url" => {
                    obj.insert(f.clone(), json!(self.html_url));
                }
                "description" => {
                    obj.insert(f.clone(), json!(self.description));
                }
                "isPrivate" => {
                    obj.insert(f.clone(), json!(self.private));
                }
                _ => {}
            }
        }
        Value::Object(obj)
    }
}

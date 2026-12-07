use std::path::PathBuf;
use winnow_args::{Args, Subcommand, ValueEnum};

/// Work seamlessly with GitHub from the command line (minimal stacked-PR subset).
#[derive(Args, Debug)]
#[arg(name = "gh", version, arg_required_else_help)]
pub struct Cli {
    /// Select another repository using the [HOST/]OWNER/REPO format
    #[arg(short = 'R', long, global)]
    pub repo: Option<String>,

    #[arg(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Manage pull requests
    Pr(PrArgs),
    /// Manage repositories
    Repo(RepoArgs),
    /// Authenticate gh and git with GitHub
    Auth(AuthArgs),
}

#[derive(Args, Debug)]
#[arg(arg_required_else_help)]
pub struct PrArgs {
    #[arg(subcommand)]
    pub command: PrCommand,
}

#[derive(Subcommand, Debug)]
pub enum PrCommand {
    /// Create a pull request
    Create {
        /// The branch into which you want your code merged
        #[arg(short = 'B', long)]
        base: Option<String>,
        /// The branch that contains commits for your pull request (default [current branch])
        #[arg(short = 'H', long)]
        head: Option<String>,
        /// Title for the pull request
        #[arg(short, long)]
        title: Option<String>,
        /// Body for the pull request
        #[arg(short, long)]
        body: Option<String>,
        /// Read body text from file (use "-" to read from standard input)
        #[arg(short = 'F', long = "body-file")]
        body_file: Option<PathBuf>,
        /// Use commit info for title and body
        #[arg(short, long)]
        fill: bool,
        /// Mark pull request as a draft
        #[arg(short, long)]
        draft: bool,
        /// Add labels by name
        #[arg(short, long)]
        label: Vec<String>,
        /// Request reviews from people or teams by their handle
        #[arg(short, long)]
        reviewer: Vec<String>,
        /// Assign people by their login. Use "@me" to self-assign.
        #[arg(short, long)]
        assignee: Vec<String>,
    },

    /// List pull requests in a repository
    #[arg(alias = "ls")]
    List {
        /// Filter by state: {open|closed|merged|all}
        #[arg(short, long, default = "open")]
        state: PrState,
        /// Filter by base branch
        #[arg(short = 'B', long)]
        base: Option<String>,
        /// Filter by head branch
        #[arg(short = 'H', long)]
        head: Option<String>,
        /// Filter by author
        #[arg(short = 'A', long)]
        author: Option<String>,
        /// Filter by assignee
        #[arg(short, long)]
        assignee: Option<String>,
        /// Filter by label
        #[arg(short, long)]
        label: Vec<String>,
        /// Filter by draft state
        #[arg(short, long)]
        draft: bool,
        /// Maximum number of items to fetch
        #[arg(short = 'L', long, default = "30")]
        limit: usize,
        /// Output JSON with the specified fields
        #[arg(long)]
        json: Vec<String>,
    },

    /// View a pull request
    View {
        /// Pull request number, URL, or branch name
        #[arg(positional)]
        target: Option<String>,
        /// View pull request comments
        #[arg(short, long)]
        comments: bool,
        /// Output JSON with the specified fields
        #[arg(long)]
        json: Vec<String>,
    },

    /// Edit a pull request
    Edit {
        /// Pull request number, URL, or branch name
        #[arg(positional)]
        target: Option<String>,
        /// Change the base branch for this pull request
        #[arg(short = 'B', long)]
        base: Option<String>,
        /// Set the new title
        #[arg(short, long)]
        title: Option<String>,
        /// Set the new body
        #[arg(short, long)]
        body: Option<String>,
        /// Read body text from file (use "-" to read from standard input)
        #[arg(short = 'F', long = "body-file")]
        body_file: Option<PathBuf>,
        /// Add labels by name
        #[arg(long = "add-label")]
        add_label: Vec<String>,
        /// Remove labels by name
        #[arg(long = "remove-label")]
        remove_label: Vec<String>,
        /// Add reviewers by their login
        #[arg(long = "add-reviewer")]
        add_reviewer: Vec<String>,
        /// Remove reviewers by their login
        #[arg(long = "remove-reviewer")]
        remove_reviewer: Vec<String>,
        /// Add assigned users by their login (supports "@me")
        #[arg(long = "add-assignee")]
        add_assignee: Vec<String>,
        /// Remove assigned users by their login (supports "@me")
        #[arg(long = "remove-assignee")]
        remove_assignee: Vec<String>,
    },

    /// Mark a pull request as ready for review
    Ready {
        /// Pull request number, URL, or branch name
        #[arg(positional)]
        target: Option<String>,
        /// Convert a pull request to "draft"
        #[arg(long)]
        undo: bool,
    },

    /// Merge a pull request
    Merge {
        /// Pull request number, URL, or branch name
        #[arg(positional)]
        target: Option<String>,
        /// Merge the commits with the base branch
        #[arg(short, long)]
        merge: bool,
        /// Squash the commits into one commit and merge it into the base branch
        #[arg(short, long)]
        squash: bool,
        /// Rebase the commits onto the base branch
        #[arg(short, long)]
        rebase: bool,
        /// Delete the local and remote branch after merge
        #[arg(short, long = "delete-branch")]
        delete_branch: bool,
        /// Subject text for the merge commit
        #[arg(short = 't', long)]
        subject: Option<String>,
        /// Body text for the merge commit
        #[arg(short, long)]
        body: Option<String>,
        /// Read body text from file (use "-" to read from standard input)
        #[arg(short = 'F', long = "body-file")]
        body_file: Option<PathBuf>,
        /// Automatically merge only after necessary requirements are met
        #[arg(long)]
        auto: bool,
    },

    /// Close a pull request
    Close {
        /// Pull request number, URL, or branch name
        #[arg(positional)]
        target: Option<String>,
        /// Leave a closing comment
        #[arg(short, long)]
        comment: Option<String>,
        /// Delete the local and remote branch after close
        #[arg(short, long = "delete-branch")]
        delete_branch: bool,
    },
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    Open,
    Closed,
    Merged,
    All,
}

#[derive(Args, Debug)]
#[arg(arg_required_else_help)]
pub struct RepoArgs {
    #[arg(subcommand)]
    pub command: RepoCommand,
}

#[derive(Subcommand, Debug)]
pub enum RepoCommand {
    /// View a repository
    View {
        /// Repository in [HOST/]OWNER/REPO format
        #[arg(positional)]
        repository: Option<String>,
        /// Output JSON with the specified fields
        #[arg(long)]
        json: Vec<String>,
    },
}

#[derive(Args, Debug)]
#[arg(arg_required_else_help)]
pub struct AuthArgs {
    #[arg(subcommand)]
    pub command: AuthCommand,
}

#[derive(Subcommand, Debug)]
pub enum AuthCommand {
    /// Print the authentication token gh uses for a hostname
    Token {
        /// The hostname of the GitHub instance authenticated with
        #[arg(long)]
        hostname: Option<String>,
    },
    /// Display active account and authentication state
    Status {
        /// Check a specific hostname's authentication status
        #[arg(long)]
        hostname: Option<String>,
    },
    /// Authenticate with GitHub via a browser one-time code
    Login {
        /// The hostname of the GitHub instance to authenticate with
        #[arg(long)]
        hostname: Option<String>,
        /// Read the token from standard input instead of the browser flow
        #[arg(short = 't', long = "with-token")]
        with_token: bool,
        /// OAuth scopes to request (default: repo,read:org,gist,workflow)
        #[arg(short = 's', long)]
        scopes: Vec<String>,
    },
}

//! `xtrackr user add`: create a user, a workspace they own and optionally a site (bootstrap when signup is closed).
use std::io::BufRead;

use anyhow::{Context, Result, bail};
use chrono::Utc;
use xtrackr_core::components::account::Accounts;
use xtrackr_core::db;

use crate::config;

const USAGE: &str =
    "usage: xtrackr user add --username NAME --workspace NAME [--site HOST]  (password on stdin)";

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    username: String,
    workspace: String,
    site: Option<String>,
}

fn parse(args: &[String]) -> Result<Args> {
    let Some((cmd, rest)) = args.split_first() else {
        bail!("{USAGE}");
    };
    if cmd != "add" {
        bail!("unknown command {cmd:?}; {USAGE}");
    }
    let mut out = Args::default();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let value = it
            .next()
            .with_context(|| format!("{flag} needs a value; {USAGE}"))?;
        match flag.as_str() {
            "--username" => out.username = value.clone(),
            "--workspace" => out.workspace = value.clone(),
            "--site" => out.site = Some(value.clone()),
            _ => bail!("unknown option {flag:?}; {USAGE}"),
        }
    }
    if out.username.is_empty() || out.workspace.trim().is_empty() {
        bail!("{USAGE}");
    }
    Ok(out)
}

/// One line, without the line ending.
fn read_password(mut input: impl BufRead) -> Result<String> {
    let mut line = String::new();
    input
        .read_line(&mut line)
        .context("read password from stdin")?;
    let password = line.trim_end_matches(['\r', '\n']);
    if password.is_empty() {
        bail!("expected the password on stdin");
    }
    Ok(password.to_owned())
}

pub async fn run(args: &[String]) -> Result<()> {
    let args = parse(args)?;
    let password = read_password(std::io::stdin().lock())?;
    let pool = db::connect(&config::database_url()?, 1)
        .await
        .context("connect to PostgreSQL")?;
    let accounts = Accounts::new(pool.clone());
    let now = Utc::now();
    let user = accounts
        .sign_up(&args.username, &password, args.workspace.trim(), now)
        .await
        .context("create user")?;
    println!("created user {} (id {})", user.username, user.id);
    if let Some(site) = &args.site {
        let tenant = accounts
            .workspaces(user.id)
            .await
            .context("list workspaces")?
            .first()
            .map(|w| w.id)
            .context("the new workspace is missing")?;
        let host = accounts
            .add_site(user.id, tenant, site, now)
            .await
            .context("add site")?;
        println!("added site {host}; restart a running server to collect for it");
    }
    pool.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parses_add() {
        let a = parse(&s(&[
            "add",
            "--username",
            "ann",
            "--workspace",
            "Ann Co",
            "--site",
            "a.com",
        ]))
        .unwrap();
        assert_eq!(
            a,
            Args {
                username: "ann".into(),
                workspace: "Ann Co".into(),
                site: Some("a.com".into())
            }
        );
        assert!(
            parse(&s(&["add", "--username", "ann", "--workspace", "W"]))
                .unwrap()
                .site
                .is_none()
        );
        for bad in [
            &["add"][..],
            &["remove", "--username", "a", "--workspace", "w"],
            &["add", "--username", "a"],
            &["add", "--username", "a", "--workspace"],
            &[
                "add",
                "--username",
                "a",
                "--workspace",
                "w",
                "--password",
                "p",
            ],
        ] {
            assert!(parse(&s(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn password_is_one_line() {
        assert_eq!(
            read_password(&b"secret pass\r\nnext"[..]).unwrap(),
            "secret pass"
        );
        assert_eq!(read_password(&b"no newline"[..]).unwrap(), "no newline");
        assert!(read_password(&b"\n"[..]).is_err());
        assert!(read_password(&b""[..]).is_err());
    }
}

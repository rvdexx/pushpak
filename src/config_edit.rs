use std::path::Path;

use anyhow::{Context, Result, bail};
use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::config::Config;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Bool(bool),
    Text(String),
    List(Vec<String>),
}

impl Value {
    fn into_item(self) -> Item {
        match self {
            Value::Int(n) => value(n),
            Value::Bool(b) => value(b),
            Value::Text(s) => value(s),
            Value::List(items) => {
                let mut array = Array::new();
                for item in items {
                    array.push(item);
                }
                value(array)
            }
        }
    }
}

pub fn set(file: &Path, path: &[&str], new: Value) -> Result<Config> {
    edit(file, |doc| {
        let (key, parents) = split(path)?;
        let table = table_at(doc, parents)?;
        let mut item = new.into_item();
        let old_decor = table
            .get(key)
            .and_then(Item::as_value)
            .map(|old| old.decor().clone());
        if let (Some(decor), Some(fresh)) = (old_decor, item.as_value_mut()) {
            *fresh.decor_mut() = decor;
        }
        match table.get_mut(key) {
            Some(slot) => *slot = item,
            None => {
                table.insert(key, item);
            }
        }
        Ok(())
    })
}

pub fn remove(file: &Path, path: &[&str]) -> Result<Config> {
    edit(file, |doc| {
        let (key, parents) = split(path)?;
        let table = table_at(doc, parents)?;
        table.remove(key);
        if table.is_empty() && !parents.is_empty() {
            table.set_implicit(false);
        }
        Ok(())
    })
}

pub fn set_table(file: &Path, path: &[&str], fields: &[(&str, Value)]) -> Result<Config> {
    edit(file, |doc| {
        let (key, parents) = split(path)?;
        let mut table = Table::new();
        for (name, field) in fields {
            table.insert(name, field.clone().into_item());
        }
        table_at(doc, parents)?.insert(key, Item::Table(table));
        Ok(())
    })
}

pub fn has(file: &Path, path: &[&str]) -> Result<bool> {
    let doc = read(file)?;
    let mut item = doc.as_item();
    for name in path {
        match item.get(name) {
            Some(inner) => item = inner,
            None => return Ok(false),
        }
    }
    Ok(true)
}

fn read(file: &Path) -> Result<DocumentMut> {
    let current = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err).with_context(|| format!("read {}", file.display())),
    };
    current
        .parse()
        .with_context(|| format!("{} is not valid TOML", file.display()))
}

fn split<'a>(path: &'a [&'a str]) -> Result<(&'a str, &'a [&'a str])> {
    match path.split_last() {
        Some((key, parents)) => Ok((key, parents)),
        None => bail!("empty setting path"),
    }
}

fn table_at<'a>(doc: &'a mut DocumentMut, parents: &[&str]) -> Result<&'a mut Table> {
    let mut table = doc.as_table_mut();
    for name in parents {
        let item = table.entry(name).or_insert_with(|| {
            let mut fresh = Table::new();
            fresh.set_implicit(true);
            Item::Table(fresh)
        });
        table = item
            .as_table_mut()
            .with_context(|| format!("{name} in the config file is not a table"))?;
    }
    Ok(table)
}

fn edit(file: &Path, change: impl FnOnce(&mut DocumentMut) -> Result<()>) -> Result<Config> {
    let mut doc = read(file)?;
    change(&mut doc)?;
    let text = doc.to_string();
    let config: Config = toml::from_str(&text).context("the new value does not fit the config")?;
    write_atomically(file, &text)?;
    Ok(config)
}

fn write_atomically(file: &Path, text: &str) -> Result<()> {
    let real = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let dir = real.parent().context("config file has no folder")?;
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".config-{}.toml", uuid::Uuid::new_v4()));
    std::fs::write(&temp, text).with_context(|| format!("write {}", temp.display()))?;
    std::fs::rename(&temp, &real).with_context(|| format!("replace {}", real.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HAND_WRITTEN: &str = "\
# my pushpak settings
max_workers = 5 # keep it small
return_key = \"B\"

[collector]
# who I am
about_me = \"Dex\"

[repos.\"acme/webapp\"]
path = \"~/acme/webapp\"
base = \"develop\"
worktrees = \"~/acme/webapp.wt\"
";

    fn file_with(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        std::fs::write(&file, text).unwrap();
        (dir, file)
    }

    #[test]
    fn a_change_keeps_comments_and_unknown_keys() {
        let (_dir, file) = file_with(HAND_WRITTEN);
        let config = set(&file, &["max_workers"], Value::Int(3)).unwrap();
        assert_eq!(config.max_workers, 3);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("# my pushpak settings"));
        assert!(text.contains("max_workers = 3"));
        assert!(text.contains("# keep it small"));
        assert!(text.contains("return_key = \"B\""));
        assert!(text.contains("# who I am"));
    }

    #[test]
    fn nested_values_create_their_table_when_missing() {
        let (_dir, file) = file_with(HAND_WRITTEN);
        let config = set(&file, &["work_hours", "start_hour"], Value::Int(8)).unwrap();
        assert_eq!(config.work_hours.start_hour, 8);
        let config = set(
            &file,
            &["collector", "model"],
            Value::Text("claude-opus-5-5".into()),
        )
        .unwrap();
        assert_eq!(config.collector.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(config.collector.about_me, "Dex");
    }

    #[test]
    fn removing_a_key_brings_back_its_default() {
        let (_dir, file) = file_with(HAND_WRITTEN);
        set(
            &file,
            &["worker_model"],
            Value::Text("claude-opus-5-5".into()),
        )
        .unwrap();
        let config = remove(&file, &["worker_model"]).unwrap();
        assert_eq!(config.worker_model, None);
        assert!(
            !std::fs::read_to_string(&file)
                .unwrap()
                .contains("worker_model")
        );
    }

    #[test]
    fn a_value_of_the_wrong_type_is_refused_and_the_file_is_untouched() {
        let (_dir, file) = file_with(HAND_WRITTEN);
        let err = set(&file, &["max_workers"], Value::Text("many".into())).unwrap_err();
        assert!(err.to_string().contains("does not fit"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), HAND_WRITTEN);
    }

    #[test]
    fn lists_are_written_as_toml_arrays() {
        let (_dir, file) = file_with(HAND_WRITTEN);
        let asks = vec!["mcp__claude_ai_Slack__slack_send_message".to_string()];
        let config = set(
            &file,
            &["outward", "autopilot_asks"],
            Value::List(asks.clone()),
        )
        .unwrap();
        assert_eq!(config.outward.autopilot_asks, asks);
    }

    #[test]
    fn a_repo_table_can_be_added_and_removed() {
        let (_dir, file) = file_with(HAND_WRITTEN);
        let config = set_table(
            &file,
            &["repos", "acme/api"],
            &[
                ("path", Value::Text("~/acme/api".into())),
                ("base", Value::Text("main".into())),
                ("worktrees", Value::Text("~/acme/api.wt".into())),
            ],
        )
        .unwrap();
        assert_eq!(config.repos["acme/api"].base, "main");
        assert!(config.repos.contains_key("acme/webapp"));
        let config = remove(&file, &["repos", "acme/api"]).unwrap();
        assert!(!config.repos.contains_key("acme/api"));
    }

    #[test]
    fn a_new_repo_table_does_not_leave_an_empty_parent_header() {
        let (_dir, file) = file_with("max_workers = 2\n");
        assert!(!has(&file, &["repos"]).unwrap());
        set_table(
            &file,
            &["repos", "me/x"],
            &[
                ("path", Value::Text("~/x".into())),
                ("base", Value::Text("main".into())),
                ("worktrees", Value::Text("~/x.wt".into())),
            ],
        )
        .unwrap();
        assert!(has(&file, &["repos", "me/x"]).unwrap());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("[repos]\n"));
        assert!(text.contains("[repos.\"me/x\"]"));
    }

    #[test]
    fn removing_the_last_repo_keeps_an_empty_repos_table() {
        let (_dir, file) = file_with(HAND_WRITTEN);
        let config = remove(&file, &["repos", "acme/webapp"]).unwrap();
        assert!(config.repos.is_empty());
        assert!(std::fs::read_to_string(&file).unwrap().contains("[repos]"));
    }

    #[test]
    fn a_missing_file_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        let config = set(&file, &["max_workers"], Value::Int(2)).unwrap();
        assert_eq!(config.max_workers, 2);
        assert!(file.exists());
    }

    #[test]
    fn a_symlinked_file_is_written_through_the_link() {
        let (dir, real) = file_with(HAND_WRITTEN);
        let link = dir.path().join("link.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        set(&link, &["max_workers"], Value::Int(4)).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(
            std::fs::read_to_string(&real)
                .unwrap()
                .contains("max_workers = 4")
        );
    }
}

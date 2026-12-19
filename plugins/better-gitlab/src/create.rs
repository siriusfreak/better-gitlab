//! Panel estilo PyCharm para crear Merge Requests: formulario nativo persistente.
//!
//! El comando anterior pedia ramas/titulo/descripcion por pickers en cadena.
//! Este panel mantiene el borrador en `storage` (la instancia se reclama en
//! reposo) y valida antes del POST como en la captura (`Unable to create...`).

use openidea_plugin::Error;
use openidea_plugin::host::storage;
use openidea_plugin::views::{Field, FieldValue};

use crate::api::{self, User};

pub const SOURCE_KEY: &str = "create-source";
pub const TARGET_KEY: &str = "create-target";
pub const TITLE_KEY: &str = "create-title";
pub const DESC_KEY: &str = "create-description";
pub const SQUASH_KEY: &str = "create-squash";
pub const REMOVE_KEY: &str = "create-remove-branch";
pub const DRAFT_KEY: &str = "create-draft";
pub const ASSIGNEE_KEY: &str = "create-assignee";
pub const REVIEWERS_KEY: &str = "create-reviewers";
pub const LABELS_KEY: &str = "create-labels";
pub const STATUS_KEY: &str = "create-status";

/// Listas para los `Choice` del formulario, cargadas por repo.
#[derive(Default)]
pub struct CreateState {
    pub loaded_for: Option<String>,
    pub sources: Vec<String>,
    pub targets: Vec<String>,
    pub members: Vec<User>,
    pub labels: Vec<String>,
}

impl CreateState {
    pub fn reset(&mut self) {
        self.loaded_for = None;
        self.sources.clear();
        self.targets.clear();
        self.members.clear();
        self.labels.clear();
    }
}

pub fn get(key: &str) -> String {
    storage::get(key).ok().flatten().unwrap_or_default()
}

pub fn get_bool(key: &str, default: bool) -> bool {
    match storage::get(key).ok().flatten().as_deref() {
        Some("true") => true,
        Some("false") => false,
        _ => default,
    }
}

fn set(key: &str, value: &str) -> Result<(), Error> {
    match value.is_empty() {
        true => storage::delete(key),
        false => storage::set(key, value),
    }
}

pub fn save_field(key: &str, value: &str) -> Result<(), Error> {
    match key {
        ASSIGNEE_KEY if value.trim() == "Unassigned" => set(key, ""),
        SOURCE_KEY | TARGET_KEY | TITLE_KEY | DESC_KEY | ASSIGNEE_KEY | REVIEWERS_KEY
        | LABELS_KEY => set(key, value.trim()),
        SQUASH_KEY | REMOVE_KEY | DRAFT_KEY => storage::set(key, &(value == "true").to_string()),
        _ => Ok(()),
    }
}

/// `Unable to create merge request from X to Y` cuando no hay forma de crearlo.
pub fn validation(source: &str, target: &str, title: &str) -> Option<String> {
    if source.is_empty() || target.is_empty() {
        return Some("Pick a source and a target branch first.".into());
    }
    if source == target {
        return Some(format!(
            "Unable to create merge request from {source} to {target}"
        ));
    }
    if title.trim().is_empty() {
        return Some("Write a title first.".into());
    }
    if crate::safe::ref_name(source).is_err() || crate::safe::ref_name(target).is_err() {
        return Some("Pick valid branch names first.".into());
    }
    None
}

pub fn assignee_id(members: &[User], username: &str) -> Option<u64> {
    let username = username.trim();
    if username.is_empty() || username == "Unassigned" {
        return None;
    }
    members
        .iter()
        .find(|u| u.username == username)
        .map(|u| u.id)
}

pub fn reviewer_ids(members: &[User], csv: &str) -> Vec<u64> {
    let names: Vec<&str> = csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    members
        .iter()
        .filter(|u| names.contains(&u.username.as_str()))
        .map(|u| u.id)
        .collect()
}

pub fn label_list(csv: &str) -> Vec<String> {
    csv.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub struct CreateInput<'a> {
    pub source: &'a str,
    pub target: &'a str,
    pub title: &'a str,
    pub desc: &'a str,
    pub squash: bool,
    pub remove: bool,
    pub draft: bool,
    pub assignee: Option<u64>,
    pub reviewers: Vec<u64>,
    pub labels: Vec<String>,
}

pub fn into_request(input: &CreateInput) -> Result<api::NewMergeRequest, Error> {
    let title = input.title.trim();
    if title.is_empty() {
        return Err("Write a title first.".into());
    }
    let title = match input.draft && !title.to_ascii_lowercase().starts_with("draft:") {
        true => format!("Draft: {title}"),
        false => title.to_owned(),
    };
    Ok(api::NewMergeRequest {
        source_branch: crate::safe::ref_name(input.source.trim())?.to_owned(),
        target_branch: crate::safe::ref_name(input.target.trim())?.to_owned(),
        title,
        description: input.desc.to_owned(),
        assignee_id: input.assignee,
        reviewer_ids: input.reviewers.clone(),
        labels: input.labels.clone(),
        squash: input.squash,
        remove_source_branch: input.remove,
    })
}

fn choice_or_text(options: &[String], selected: &str) -> FieldValue {
    if options.is_empty() {
        return FieldValue::Text(selected.to_owned());
    }
    let current = match options.iter().any(|o| o == selected) {
        true => selected.to_owned(),
        false => options.first().cloned().unwrap_or_default(),
    };
    FieldValue::Choice(options.to_vec(), current)
}

/// Campos del panel. Los multi-valor (reviewers/labels) se editan con pickers.
pub fn fields(state: &CreateState) -> Vec<Field> {
    let source = get(SOURCE_KEY);
    let target = get(TARGET_KEY);
    let title = get(TITLE_KEY);
    let desc = get(DESC_KEY);
    let assignee = get(ASSIGNEE_KEY);
    let reviewers = get(REVIEWERS_KEY);
    let labels = get(LABELS_KEY);

    let mut member_names: Vec<String> = vec!["Unassigned".into()];
    member_names.extend(state.members.iter().map(|u| u.username.clone()));
    let assignee_value = match assignee.is_empty() {
        true => "Unassigned".into(),
        false => assignee,
    };
    let reviewers_value = match reviewers.is_empty() {
        true => "No reviewers".into(),
        false => reviewers,
    };
    let labels_value = match labels.is_empty() {
        true => "No labels".into(),
        false => labels,
    };

    vec![
        Field::new(
            "create-base",
            "Base branch (remote)",
            choice_or_text(&state.targets, &target),
        ),
        Field::new(
            "create-head",
            "Head branch (local)",
            choice_or_text(&state.sources, &source),
        ),
        Field::new(TITLE_KEY, "Title", FieldValue::Text(title)),
        Field::new(DESC_KEY, "Description", FieldValue::Multiline(desc)),
        Field::new(
            ASSIGNEE_KEY,
            "Assignee",
            FieldValue::Choice(member_names, assignee_value),
        ),
        Field::new(
            "create-reviewers-ro",
            "Reviewers",
            FieldValue::readonly_text(&reviewers_value, false),
        ),
        Field::new(
            "create-labels-ro",
            "Labels",
            FieldValue::readonly_text(&labels_value, false),
        ),
        Field::new(
            SQUASH_KEY,
            "Squash commits before merging",
            FieldValue::Checkbox(get_bool(SQUASH_KEY, false)),
        ),
        Field::new(
            REMOVE_KEY,
            "Delete source branch after merging",
            FieldValue::Checkbox(get_bool(REMOVE_KEY, true)),
        ),
        Field::new(
            DRAFT_KEY,
            "Create as draft",
            FieldValue::Checkbox(get_bool(DRAFT_KEY, false)),
        ),
    ]
}

pub fn set_status(message: &str) -> Result<(), Error> {
    set(STATUS_KEY, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_branch_is_refused_like_pycharm() {
        let error = validation("main", "main", "Title").unwrap();
        assert!(
            error.contains("Unable to create merge request from main to main"),
            "{error}"
        );
    }

    #[test]
    fn empty_title_is_refused() {
        assert!(validation("feature", "main", "  ").is_some());
        assert!(validation("feature", "main", "Title").is_none());
    }

    #[test]
    fn draft_prefix_is_added_once() {
        let input = |title: &'static str, draft: bool| CreateInput {
            source: "feature",
            target: "main",
            title,
            desc: "",
            squash: false,
            remove: true,
            draft,
            assignee: None,
            reviewers: vec![],
            labels: vec![],
        };
        let request = into_request(&input("Title", true)).unwrap();
        assert_eq!(request.title, "Draft: Title");
        let request = into_request(&input("Draft: Title", true)).unwrap();
        assert_eq!(request.title, "Draft: Title");
    }

    #[test]
    fn reviewers_resolve_by_username() {
        let members = vec![
            User {
                id: 2,
                username: "ann".into(),
                name: "Ann".into(),
                ..User::default()
            },
            User {
                id: 3,
                username: "bob".into(),
                name: "Bob".into(),
                ..User::default()
            },
        ];
        assert_eq!(reviewer_ids(&members, "ann, bob"), vec![2, 3]);
        assert_eq!(assignee_id(&members, "ann"), Some(2));
        assert_eq!(assignee_id(&members, "Unassigned"), None);
    }
}

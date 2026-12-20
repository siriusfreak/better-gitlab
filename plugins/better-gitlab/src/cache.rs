//! Merge request data kept in plugin storage, so the GitLab window shows the list and Details at once
//! and refreshes them afterwards. Entries belong to one server, account slot and project; a change of
//! server or token drops them all. At most [`MAX_DETAILS`] merge requests are kept, newest use first,
//! and an entry over [`MAX_ENTRY`] bytes is not kept.
use openidea_plugin::host::storage;
use serde::{Deserialize, Serialize};

use crate::api::{self, Approvals, Discussion, DraftNote, MergeRequest};

const PREFIX: &str = "gl-cache:";
const SCOPE_KEY: &str = "gl-cache:scope";
const INDEX_KEY: &str = "gl-cache:index";
pub(crate) const MAX_DETAILS: usize = 40;
pub(crate) const MAX_ENTRY: usize = 512 * 1024;
/// A cached Details younger than this is shown without asking GitLab again.
pub(crate) const FRESH_SECS: u64 = 120;

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Everything Details shows for one merge request.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct DetailsSnapshot {
    pub at: u64,
    pub mr: MergeRequest,
    pub approvals: Approvals,
    pub drafts: Vec<DraftNote>,
    pub discussions: Vec<Discussion>,
}

/// One filter's merge request list.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct ListSnapshot {
    pub at: u64,
    /// GitLab's `updated_at` of the newest entry, for the next `updated_after` read.
    pub newest: String,
    pub more: bool,
    pub mrs: Vec<MergeRequest>,
}

fn fnv(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Server, account slot and project: whose data an entry is.
fn scope(project: &str) -> String {
    fnv(&format!("{}\n{}\n{project}", api::server(), api::token()))
}

/// Drops every entry when the server or the account slot changed since they were written.
fn check_account() {
    let account = fnv(&format!("{}\n{}", api::server(), api::token()));
    if storage::get(SCOPE_KEY).ok().flatten().as_deref() == Some(account.as_str()) {
        return;
    }
    clear();
    let _ = storage::set(SCOPE_KEY, &account);
}

/// Drops all cached merge request data.
pub(crate) fn clear() {
    for (key, _) in index() {
        let _ = storage::delete(&key);
    }
    let _ = storage::delete(INDEX_KEY);
    let _ = storage::delete(ME_KEY);
}

fn index() -> Vec<(String, u64)> {
    storage::get(INDEX_KEY).ok().flatten().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
}

fn touch(key: &str) {
    let mut entries: Vec<(String, u64)> = index().into_iter().filter(|(k, _)| k != key).collect();
    entries.push((key.to_owned(), now_secs()));
    // Oldest use first: evict details beyond the cap (lists are a handful per project).
    let details: Vec<String> = entries.iter().filter(|(k, _)| k.contains(":mr:") || k.contains(":raw:") || k.contains(":list:")).map(|(k, _)| k.clone()).collect();
    if details.len() > MAX_DETAILS {
        for evicted in &details[..details.len() - MAX_DETAILS] {
            let _ = storage::delete(evicted);
            entries.retain(|(k, _)| k != evicted);
        }
    }
    let _ = storage::set(INDEX_KEY, &serde_json::to_string(&entries).unwrap_or_default());
}

fn save<T: Serialize>(key: &str, value: &T) {
    let Ok(json) = serde_json::to_string(value) else { return };
    if json.len() > MAX_ENTRY {
        let _ = storage::delete(key);
        return;
    }
    if storage::set(key, &json).is_ok() {
        touch(key);
    }
}

fn load<T: for<'de> Deserialize<'de>>(key: &str) -> Option<T> {
    check_account();
    let value: Option<T> = storage::get(key).ok().flatten().and_then(|text| serde_json::from_str(&text).ok());
    crate::timing::cache(value.is_some());
    if value.is_some() {
        touch(key);
    }
    value
}

fn details_key(project: &str, iid: u64) -> String {
    format!("{PREFIX}mr:{}:{iid}", scope(project))
}

fn list_key(project: &str, filter: &str) -> String {
    format!("{PREFIX}list:{}:{}", scope(project), fnv(filter))
}

pub(crate) fn load_details(project: &str, iid: u64) -> Option<DetailsSnapshot> {
    load(&details_key(project, iid))
}

pub(crate) fn save_details(project: &str, snapshot: &DetailsSnapshot) {
    check_account();
    save(&details_key(project, snapshot.mr.iid), snapshot);
}

pub(crate) fn load_list(project: &str, filter: &str) -> Option<ListSnapshot> {
    load(&list_key(project, filter))
}

pub(crate) fn save_list(project: &str, filter: &str, snapshot: &ListSnapshot) {
    check_account();
    // Long descriptions would push a long list over the entry limit; the list shows none of them,
    // and Details reads the merge request itself.
    let mut snapshot = snapshot.clone();
    for mr in &mut snapshot.mrs {
        if let Some(description) = mr.description.as_mut()
            && description.len() > LIST_DESCRIPTION
        {
            let mut end = LIST_DESCRIPTION;
            while !description.is_char_boundary(end) {
                end -= 1;
            }
            description.truncate(end);
            description.push('…');
        }
    }
    save(&list_key(project, filter), &snapshot);
}

/// The part of each description a cached list keeps.
const LIST_DESCRIPTION: usize = 2000;

/// Reads Details of `iid` from GitLab: the merge request, approvals, your pending review and the threads.
pub(crate) fn fetch_details(project: &str, iid: u64) -> Result<DetailsSnapshot, openidea_plugin::Error> {
    let api = api::Project(project);
    Ok(DetailsSnapshot {
        at: now_secs(),
        mr: api.merge_request(iid)?,
        approvals: api.approvals(iid)?,
        drafts: api.draft_notes(iid)?,
        discussions: api.discussions(iid)?,
    })
}

const ME_KEY: &str = "gl-cache:me";

/// The signed-in user, for the current server and account slot.
pub(crate) fn load_me() -> Option<api::User> {
    check_account();
    serde_json::from_str(&storage::get(ME_KEY).ok()??).ok()
}

/// Asks GitLab who "me" is again next time (after a 401: maybe another account's token).
pub(crate) fn forget_me() {
    let _ = storage::delete(ME_KEY);
}

pub(crate) fn save_me(me: &api::User) {
    check_account();
    // A token of another account in the same slot: what was cached belongs to that account.
    if load_me().is_some_and(|old| old.id != 0 && old.id != me.id) {
        clear();
    }
    if let Ok(json) = serde_json::to_string(me) {
        let _ = storage::set(ME_KEY, &json);
    }
}

/// A short stable hash of `text`, for keys that must stay short.
pub(crate) fn short_hash(text: &str) -> String {
    fnv(text)
}

fn raw_key(name: &str) -> String {
    format!("{PREFIX}raw:{}", fnv(&format!("{}\n{}\n{name}", api::server(), api::token())))
}

/// Any other cached value (per server and account slot), with the same size cap and eviction.
pub(crate) fn load_raw<T: for<'de> Deserialize<'de>>(name: &str) -> Option<T> {
    load(&raw_key(name))
}

pub(crate) fn save_raw<T: Serialize>(name: &str, value: &T) {
    check_account();
    save(&raw_key(name), value);
}

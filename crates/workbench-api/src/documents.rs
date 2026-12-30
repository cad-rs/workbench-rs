//! Generic document infrastructure (design.md §12.1/§12.2).
//!
//! The platform manages the document lifecycle (new/open/save/dirty flag/revision/undo history);
//! a Workbench registers the codec of its domain content through a [`DocumentTypeDef`], and the
//! content is stored type-erased as a [`DocumentContent`] — the platform stays out of the domain
//! data model.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::ids::{DocumentId, DocumentTypeId, ViewTypeId};
use crate::storage::Location;

/// Domain document content. Through a blanket impl, every `Clone + Send + Sync + 'static` type
/// implements it automatically.
pub trait DocumentContent: std::any::Any + Send + Sync {
    fn dup(&self) -> Box<dyn DocumentContent>;
    fn as_any(&self) -> &dyn std::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
}

impl<T> DocumentContent for T
where
    T: std::any::Any + Clone + Send + Sync,
{
    fn dup(&self) -> Box<dyn DocumentContent> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Document serialize function (supplied by the domain module; a failure returns a
/// user-readable error).
pub type DocumentSerializeFn = fn(&dyn DocumentContent) -> Result<Vec<u8>, String>;
/// After a successful save: content, its file, and the bytes written.
pub type SaveHook = fn(&mut dyn DocumentContent, &Location, &[u8]);
/// After a file is decoded: content and the location it was opened from.
pub type OpenHook = fn(&mut dyn DocumentContent, &Location);
/// A document type's stable identity (a container UUID, a domain key). None
/// means the type has no identity that survives a rename.
pub type StableIdFn = fn(&dyn DocumentContent) -> Option<String>;
/// Document deserialize function (supplied by the domain module).
pub type DocumentDeserializeFn = fn(&[u8]) -> Result<Box<dyn DocumentContent>, String>;

/// One step of a file format's upgrade path: a file's bytes in one version in, its bytes in the
/// next version out (a failure returns a user-readable error).
pub type FormatUpgrade = fn(Vec<u8>) -> Result<Vec<u8>, String>;

/// How a document type's files are versioned (`DocumentTypeDef::format`).
///
/// The domain module owns the bytes: where the version is stored and what each step changes. The
/// platform owns the policy: older files are upgraded as they are opened, files this build can't
/// read are refused before they are decoded, and the first save over an upgraded file keeps the
/// old one ([`PendingSave::keep_old_at`]).
#[derive(Clone, Copy)]
pub struct DocumentFormat {
    /// The oldest version this build still reads.
    pub oldest: u32,
    /// `upgrades[i]` turns version `oldest + i` into the next one, so adding a step is what
    /// raises the [current](Self::current) version.
    pub upgrades: &'static [FormatUpgrade],
    /// The version a file's bytes are in. A file from before the type had versions reads as
    /// the version its layout corresponds to, normally `oldest`.
    pub version_of: fn(&[u8]) -> Result<u32, String>,
}

impl DocumentFormat {
    /// The version this build writes; `serialize` must stamp files with it.
    pub const fn current(&self) -> u32 {
        self.oldest + self.upgrades.len() as u32
    }

    /// `bytes` in the current version, and the version they were in if that needed an upgrade.
    /// `title` names the file in the errors.
    fn upgrade<'a>(
        &self,
        title: &str,
        bytes: &'a [u8],
    ) -> Result<(Cow<'a, [u8]>, Option<u32>), String> {
        let found = (self.version_of)(bytes)?;
        let current = self.current();
        if found > current {
            return Err(format!(
                "\"{title}\" was saved in file format {found}, but this version of the \
                 application reads up to format {current}; update the application to open it"
            ));
        }
        if found < self.oldest {
            return Err(format!(
                "\"{title}\" was saved in file format {found}, which this version of the \
                 application no longer reads (the oldest it reads is format {})",
                self.oldest
            ));
        }
        if found == current {
            return Ok((Cow::Borrowed(bytes), None));
        }
        let mut upgraded = bytes.to_vec();
        let steps = &self.upgrades[(found - self.oldest) as usize..];
        for (step, version) in steps.iter().zip(found..) {
            upgraded = step(upgraded)
                .map_err(|e| format!("Failed to upgrade \"{title}\" from file format {version}: {e}"))?;
        }
        Ok((Cow::Owned(upgraded), Some(found)))
    }
}

/// Delegated undo hooks (supplied by the domain module; `DocumentTypeDef::undo_hooks`).
///
/// When they are supplied the platform no longer keeps a snapshot history (full clones are too
/// heavy for parametric documents); undo/redo are forwarded straight to the command history the
/// domain content keeps itself. The `undoable` argument of `commit`/`edit` has no effect on
/// delegated types — the domain content manages undoability on its own.
#[derive(Clone, Copy)]
pub struct UndoHooks {
    /// Undo one step; returns the action label.
    pub undo: fn(&mut dyn DocumentContent) -> Result<String, String>,
    /// Redo one step; returns the action label.
    pub redo: fn(&mut dyn DocumentContent) -> Result<String, String>,
    pub can_undo: fn(&dyn DocumentContent) -> bool,
    pub can_redo: fn(&dyn DocumentContent) -> bool,
}

/// Document type registration: the codec comes from the domain module; the platform defines no
/// domain schema.
///
/// The view (`open_view`) is chosen from the document's content rather than being a fixed view
/// type: one document type can open different views depending on its content.
pub struct DocumentTypeDef {
    pub id: DocumentTypeId,
    pub title: String,
    /// Associated extensions (lowercase, no dot), matched to pick the type when opening a file.
    pub extensions: Vec<String>,
    pub create_default: fn() -> Box<dyn DocumentContent>,
    pub serialize: DocumentSerializeFn,
    pub deserialize: DocumentDeserializeFn,
    /// How the type's files are versioned (None: its files have no versions to manage, such as
    /// a format defined by someone else).
    pub format: Option<DocumentFormat>,
    /// The view to open for this document's content. The platform calls it with
    /// the document's content, so one document type can open different views
    /// depending on what the document actually holds.
    pub open_view: Option<fn(&dyn DocumentContent) -> Option<crate::ids::ViewTypeId>>,
    /// Delegated undo hooks (None = the platform's snapshot undo, see [`UndoHooks`]).
    pub undo_hooks: Option<UndoHooks>,
    /// Called before a save encodes the content, so the domain can stamp
    /// metadata that belongs to the save itself (`modified_at`, a content
    /// digest, the document name). None = nothing to prepare.
    pub prepare_save: Option<fn(&mut dyn DocumentContent)>,
    /// Called after a successful save with the content, the file it now
    /// lives at, and the bytes written. The domain may record a version in
    /// a project's local store. None = nothing to record.
    pub on_saved: Option<SaveHook>,
    /// Called after a file is decoded and before the document is added, with
    /// the location it was opened from. The domain can attach runtime state
    /// that the bytes do not carry (a relative-link anchor directory).
    /// None = nothing to attach.
    pub on_open: Option<OpenHook>,
    /// The plugin this document type was contributed by, if any.
    pub source: Option<String>,
}

impl DocumentTypeDef {
    /// Attribute this document type to a plugin, so disabling the plugin
    /// removes it.
    pub fn from_source(mut self, source: impl Into<String>) -> Self {
        self.source = Some(source.into());
        self
    }
}

/// An undo history entry (snapshot style).
struct UndoEntry {
    label: String,
    before: Box<dyn DocumentContent>,
    after: Box<dyn DocumentContent>,
}

/// A document's identity as seen by tabs, links and layout persistence.
///
/// Unlike the runtime [`DocumentId`], this survives a restart: the stable id
/// is the domain's UUID (when the type registers one) and the location names
/// the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentRef {
    pub stable_id: Option<String>,
    pub type_id: DocumentTypeId,
    pub title: String,
    pub location: Option<Location>,
}

impl DocumentRef {
    pub fn of(document: &Document) -> Self {
        Self {
            stable_id: document.stable_id.clone(),
            type_id: document.type_id.clone(),
            title: document.title.clone(),
            location: document.location.clone(),
        }
    }
}

/// A semantic view reference: which document, which view type, and the
/// view's opaque state (camera, active sheet, display mode). The platform
/// persists and restores it; it never interprets `state`.
#[derive(Clone, Debug)]
pub struct ViewRef {
    pub document: Option<DocumentRef>,
    pub view: crate::ids::ViewTypeId,
    pub state: Option<serde_json::Value>,
}

/// The serialized form of a [`ViewRef`]: stable identity, file, view type and
/// opaque state. The runtime `Location` is split into provider/key.
#[derive(Serialize, Deserialize)]
struct ViewRefFile {
    #[serde(default)]
    stable_id: Option<String>,
    #[serde(default)]
    doc_type: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    key: String,
    view: String,
    #[serde(default)]
    state: Option<serde_json::Value>,
}

impl ViewRef {
    /// Encode as `<scheme>://view/<percent-encoded payload>`.
    pub fn encode(&self, scheme: &str) -> Result<String, String> {
        let location = self.document.as_ref().and_then(|doc| doc.location.as_ref());
        let file = ViewRefFile {
            stable_id: self.document.as_ref().and_then(|doc| doc.stable_id.clone()),
            doc_type: self
                .document
                .as_ref()
                .map(|doc| doc.type_id.0.clone())
                .unwrap_or_default(),
            title: self
                .document
                .as_ref()
                .map(|doc| doc.title.clone())
                .unwrap_or_default(),
            provider: location.map(|l| l.provider.clone()).unwrap_or_default(),
            key: location.map(|l| l.key.clone()).unwrap_or_default(),
            view: self.view.0.clone(),
            state: self.state.clone(),
        };
        let json = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
        Ok(format!("{scheme}://view/{}", percent_encode(&json)))
    }

    /// Decode a link produced by [`Self::encode`]; returns the scheme and the
    /// referenced view.
    pub fn decode(link: &str) -> Result<(String, ViewRef), String> {
        let (scheme, rest) = link
            .split_once("://")
            .ok_or_else(|| "not a view link: missing scheme".to_string())?;
        let payload = rest
            .strip_prefix("view/")
            .ok_or_else(|| "not a view link: expected /view/".to_string())?;
        let bytes = percent_decode(payload)?;
        let file: ViewRefFile =
            serde_json::from_slice(&bytes).map_err(|e| format!("invalid view link: {e}"))?;
        let location = if file.provider.is_empty() || file.key.is_empty() {
            None
        } else {
            Some(Location::new(file.provider, file.key))
        };
        let has_document = file.stable_id.is_some()
            || !file.doc_type.is_empty()
            || location.is_some();
        let document = has_document.then(|| DocumentRef {
            stable_id: file.stable_id,
            type_id: DocumentTypeId::new(file.doc_type),
            title: file.title,
            location,
        });
        Ok((
            scheme.to_string(),
            ViewRef {
                document,
                view: ViewTypeId::new(file.view),
                state: file.state,
            },
        ))
    }
}

fn percent_encode(input: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &byte in input {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    out
}

fn percent_decode(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err("invalid view link: truncated escape".to_string());
            }
            let high = hex_value(bytes[index + 1])?;
            let low = hex_value(bytes[index + 2])?;
            out.push(high * 16 + low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    Ok(out)
}

fn hex_value(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err("invalid view link: bad escape".to_string()),
    }
}

/// One open document.
pub struct Document {
    pub id: DocumentId,
    pub type_id: DocumentTypeId,
    /// The domain's stable identity (a container UUID, when the document type
    /// registered one with [`DocumentService::register_stable_id`]).
    pub stable_id: Option<String>,
    pub title: String,
    /// The file the document was opened from or last saved to.
    pub location: Option<Location>,
    /// The file's stamp as the document last read or wrote it: the conflict
    /// guard compares the file on disk against this before a save.
    pub file_stamp: Option<crate::storage::FileStamp>,
    /// The document is read-only: its file is read-only on disk, or the user
    /// opened it read-only because another app holds the lock.
    pub read_only: bool,
    /// The file format version the document was upgraded from when it was opened. The file
    /// itself stays in that version until the next successful save.
    pub upgraded_from: Option<u32>,
    pub dirty: bool,
    /// Document revision: incremented on every commit (including undo/redo). Background tasks
    /// check their commits against it.
    pub revision: u64,
    pub content: Box<dyn DocumentContent>,
    history: Vec<UndoEntry>,
    /// Number of history entries applied (the top of the undo stack).
    history_pos: usize,
    /// A save is in flight ([`DocumentService::begin_save`]).
    saving: bool,
}

impl Document {
    pub fn can_undo(&self) -> bool {
        self.history_pos > 0
    }
    pub fn can_redo(&self) -> bool {
        self.history_pos < self.history.len()
    }
    /// The label of the latest history entry (for display in the UI).
    pub fn last_action_label(&self) -> Option<&str> {
        self.history.get(self.history_pos.wrapping_sub(1)).map(|e| e.label.as_str())
    }
    /// Maximum undo history depth.
    pub const MAX_HISTORY: usize = 100;
}

/// The generic document service. Owned by the UI thread (background tasks can only touch
/// documents through a DocCommit).
pub struct DocumentService {
    docs: Vec<Document>,
    next_id: u64,
    types: Vec<DocumentTypeDef>,
    /// Stable-identity functions by document type (see
    /// [`Self::register_stable_id`]).
    stable_ids: Vec<(DocumentTypeId, StableIdFn)>,
    active: Option<DocumentId>,
}

impl DocumentService {
    pub fn new() -> Self {
        Self {
            docs: Vec::new(),
            next_id: 1,
            types: Vec::new(),
            stable_ids: Vec::new(),
            active: None,
        }
    }

    // ---- Type registration ----

    pub fn register_type(&mut self, def: DocumentTypeDef) -> Result<(), String> {
        if self.types.iter().any(|t| t.id == def.id) {
            return Err(format!("Duplicate document type registration: {}", def.id));
        }
        self.types.push(def);
        Ok(())
    }

    /// Register the type's stable identity. Documents of this type then carry
    /// the returned key in [`Document::stable_id`], which layout restore and
    /// links can use independently of the file path.
    pub fn register_stable_id(&mut self, type_id: DocumentTypeId, f: StableIdFn) {
        self.stable_ids.retain(|(id, _)| id != &type_id);
        self.stable_ids.push((type_id, f));
    }

    fn stable_id_of(&self, type_id: &DocumentTypeId, content: &dyn DocumentContent) -> Option<String> {
        self.stable_ids
            .iter()
            .find(|(id, _)| id == type_id)
            .and_then(|(_, f)| f(content))
    }

    pub fn types(&self) -> &[DocumentTypeDef] {
        &self.types
    }

    pub fn type_of(&self, id: &DocumentTypeId) -> Option<&DocumentTypeDef> {
        self.types.iter().find(|t| &t.id == id)
    }

    pub fn find_type_by_extension(&self, ext: &str) -> Option<&DocumentTypeDef> {
        let ext = ext.to_ascii_lowercase();
        self.types.iter().find(|t| t.extensions.contains(&ext))
    }

    // ---- Queries ----

    pub fn get(&self, id: DocumentId) -> Option<&Document> {
        self.docs.iter().find(|d| d.id == id)
    }

    pub fn get_mut(&mut self, id: DocumentId) -> Option<&mut Document> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    /// Close a document, dropping its content and history. The caller is
    /// responsible for saving or refusing dirty documents. When the active
    /// document closes, the newest remaining one becomes active.
    pub fn close(&mut self, id: DocumentId) -> Option<Document> {
        let index = self.docs.iter().position(|doc| doc.id == id)?;
        let closed = self.docs.remove(index);
        if self.active == Some(id) {
            self.active = self.docs.last().map(|doc| doc.id);
        }
        Some(closed)
    }

    pub fn docs(&self) -> impl Iterator<Item = &Document> {
        self.docs.iter()
    }

    /// The open document tied to `location`, if one is. Local paths compare
    /// by file identity, so a symlink or a relative path finds the same
    /// document as the path it was opened with.
    pub fn find_by_location(&self, location: &Location) -> Option<DocumentId> {
        self.docs
            .iter()
            .find(|doc| {
                doc.location
                    .as_ref()
                    .is_some_and(|open| open.same_file(location))
            })
            .map(|doc| doc.id)
    }

    pub fn has_unsaved(&self) -> bool {
        self.docs.iter().any(|doc| doc.dirty)
    }

    pub fn active_id(&self) -> Option<DocumentId> {
        self.active
    }

    pub fn active(&self) -> Option<&Document> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn set_active(&mut self, id: Option<DocumentId>) {
        self.active = id;
    }

    /// The document's current revision (for commit policies and tests; None means the document
    /// does not exist / is closed).
    pub fn revision(&self, id: DocumentId) -> Option<u64> {
        self.get(id).map(|d| d.revision)
    }

    /// Record the file's stamp as the document last read or wrote it, and
    /// follow its read-only flag.
    pub fn set_file_stamp(&mut self, id: DocumentId, stamp: crate::storage::FileStamp) {
        if let Some(doc) = self.get_mut(id) {
            doc.read_only = stamp.read_only;
            doc.file_stamp = Some(stamp);
        }
    }

    /// Mark the document read-only (or writable again) without touching its
    /// file stamp: an advisory lock or an explicit Open Read-Only.
    pub fn set_read_only(&mut self, id: DocumentId, read_only: bool) {
        if let Some(doc) = self.get_mut(id) {
            doc.read_only = read_only;
        }
    }

    /// Whether the document refuses edits.
    pub fn is_read_only(&self, id: DocumentId) -> bool {
        self.get(id).is_some_and(|doc| doc.read_only)
    }

    /// Whether a save is in flight (a refused conflict counts until the
    /// user chooses what to do with it).
    pub fn is_saving(&self, id: DocumentId) -> bool {
        self.get(id).is_some_and(|doc| doc.saving)
    }

    /// Typed read-only access to a document's content.
    pub fn read<T: DocumentContent, R>(
        &self,
        id: DocumentId,
        f: impl FnOnce(&T) -> R,
    ) -> Option<R> {
        self.get(id)?.content.as_any().downcast_ref::<T>().map(f)
    }

    // ---- Lifecycle ----

    pub fn create(&mut self, type_id: &DocumentTypeId, title: &str) -> Result<DocumentId, String> {
        let def = self
            .type_of(type_id)
            .ok_or_else(|| format!("Unregistered document type: {type_id}"))?;
        let content = (def.create_default)();
        Ok(self.push(type_id.clone(), title.to_string(), None, None, content))
    }

    fn push(
        &mut self,
        type_id: DocumentTypeId,
        title: String,
        location: Option<Location>,
        upgraded_from: Option<u32>,
        content: Box<dyn DocumentContent>,
    ) -> DocumentId {
        let id = DocumentId(self.next_id);
        self.next_id += 1;
        let stable_id = self.stable_id_of(&type_id, content.as_ref());
        self.docs.push(Document {
            id,
            type_id,
            stable_id,
            title,
            location,
            file_stamp: None,
            read_only: false,
            upgraded_from,
            dirty: false,
            revision: 0,
            content,
            history: Vec::new(),
            history_pos: 0,
            saving: false,
        });
        id
    }

    /// Commit new document content at a transaction boundary.
    /// `undoable=false` explicitly declares an action that cannot be undone (design.md §12.2);
    /// delegated undo types (`undo_hooks`) take no snapshots, so the argument has no effect.
    pub fn commit(
        &mut self,
        id: DocumentId,
        label: &str,
        undoable: bool,
        new_content: Box<dyn DocumentContent>,
    ) -> Result<u64, String> {
        if self.is_read_only(id) {
            return Err("The document is read-only".to_string());
        }
        let delegated = self.undo_hooks_of(id).is_some();
        let doc = self.get_mut(id).ok_or_else(|| format!("No such document: {id:?}"))?;
        if !delegated {
            if undoable {
                let before = doc.content.dup();
                doc.history.truncate(doc.history_pos);
                doc.history.push(UndoEntry {
                    label: label.to_string(),
                    before,
                    after: new_content.dup(),
                });
                if doc.history.len() > Document::MAX_HISTORY {
                    doc.history.remove(0);
                } else {
                    doc.history_pos += 1;
                }
            } else {
                // An action that cannot be undone invalidates the existing history (so undo
                // cannot return to an inconsistent state).
                doc.history.clear();
                doc.history_pos = 0;
            }
        }
        doc.content = new_content;
        doc.dirty = true;
        doc.revision += 1;
        Ok(doc.revision)
    }

    /// Typed edit: snapshot before the change, modify in place with the domain module's logic,
    /// then record the history. Delegated undo types skip the before/after snapshots (full clones
    /// are too heavy for parametric documents).
    pub fn edit<T: DocumentContent>(
        &mut self,
        id: DocumentId,
        label: &str,
        undoable: bool,
        f: impl FnOnce(&mut T),
    ) -> Result<u64, String> {
        if self.is_read_only(id) {
            return Err("The document is read-only".to_string());
        }
        let delegated = self.undo_hooks_of(id).is_some();
        let type_ok = self
            .get(id)
            .ok_or_else(|| format!("No such document: {id:?}"))?
            .content
            .as_any()
            .downcast_ref::<T>()
            .is_some();
        if !type_ok {
            return Err(format!(
                "The document content type is not {}",
                std::any::type_name::<T>()
            ));
        }
        let before = (!delegated).then(|| self.get(id).unwrap().content.dup());
        {
            let doc = self.get_mut(id).unwrap();
            let typed = doc
                .content
                .as_any_mut()
                .downcast_mut::<T>()
                .expect("type checked above");
            f(typed);
        }
        if let Some(before) = before {
            let after = self.get(id).unwrap().content.dup();
            let doc = self.get_mut(id).unwrap();
            if undoable {
                doc.history.truncate(doc.history_pos);
                doc.history.push(UndoEntry {
                    label: label.to_string(),
                    before,
                    after,
                });
                if doc.history.len() > Document::MAX_HISTORY {
                    doc.history.remove(0);
                } else {
                    doc.history_pos += 1;
                }
            } else {
                doc.history.clear();
                doc.history_pos = 0;
            }
        }
        let doc = self.get_mut(id).unwrap();
        doc.dirty = true;
        doc.revision += 1;
        Ok(doc.revision)
    }

    /// Apply a background task's DocCommit (the host has checked the revision on the UI thread).
    pub fn apply_commit(&mut self, commit: crate::tasks::DocCommit) -> Result<u64, String> {
        let revision = self.get(commit.doc_id).map(|d| d.revision);
        match revision {
            Some(r) if r == commit.expect_revision => {
                self.commit(commit.doc_id, &commit.label, commit.undoable, commit.content)
            }
            Some(r) => Err(format!(
                "Stale document revision: the task was based on r{}, the document is at r{}; \
                 rejected the commit \"{}\"",
                commit.expect_revision, r, commit.label
            )),
            None => Err(format!(
                "The document is closed; rejected the commit \"{}\"",
                commit.label
            )),
        }
    }

    // ---- Undo / redo ----

    /// The document type's delegated undo hooks (None = the platform's snapshot undo).
    fn undo_hooks_of(&self, id: DocumentId) -> Option<UndoHooks> {
        let doc = self.get(id)?;
        self.type_of(&doc.type_id)?.undo_hooks
    }

    pub fn can_undo(&self, id: DocumentId) -> bool {
        if let Some(hooks) = self.undo_hooks_of(id) {
            return self
                .get(id)
                .map(|d| (hooks.can_undo)(d.content.as_ref()))
                .unwrap_or(false);
        }
        self.get(id).map(|d| d.can_undo()).unwrap_or(false)
    }
    pub fn can_redo(&self, id: DocumentId) -> bool {
        if let Some(hooks) = self.undo_hooks_of(id) {
            return self
                .get(id)
                .map(|d| (hooks.can_redo)(d.content.as_ref()))
                .unwrap_or(false);
        }
        self.get(id).map(|d| d.can_redo()).unwrap_or(false)
    }

    pub fn undo(&mut self, id: DocumentId) -> Result<String, String> {
        if self.is_read_only(id) {
            return Err("The document is read-only".to_string());
        }
        if let Some(hooks) = self.undo_hooks_of(id) {
            let doc = self.get_mut(id).ok_or_else(|| format!("No such document: {id:?}"))?;
            let label = (hooks.undo)(doc.content.as_mut())?;
            doc.dirty = true;
            doc.revision += 1;
            return Ok(label);
        }
        let doc = self.get_mut(id).ok_or_else(|| format!("No such document: {id:?}"))?;
        if !doc.can_undo() {
            return Err("Nothing to undo".to_string());
        }
        doc.history_pos -= 1;
        let entry = &doc.history[doc.history_pos];
        doc.content = entry.before.dup();
        doc.dirty = true;
        doc.revision += 1;
        Ok(entry.label.clone())
    }

    pub fn redo(&mut self, id: DocumentId) -> Result<String, String> {
        if self.is_read_only(id) {
            return Err("The document is read-only".to_string());
        }
        if let Some(hooks) = self.undo_hooks_of(id) {
            let doc = self.get_mut(id).ok_or_else(|| format!("No such document: {id:?}"))?;
            let label = (hooks.redo)(doc.content.as_mut())?;
            doc.dirty = true;
            doc.revision += 1;
            return Ok(label);
        }
        let doc = self.get_mut(id).ok_or_else(|| format!("No such document: {id:?}"))?;
        if !doc.can_redo() {
            return Err("Nothing to redo".to_string());
        }
        let entry = &doc.history[doc.history_pos];
        let label = entry.label.clone();
        doc.content = entry.after.dup();
        doc.history_pos += 1;
        doc.dirty = true;
        doc.revision += 1;
        Ok(label)
    }

    // ---- Open and save ----
    //
    // The service only encodes and decodes: reading and writing the file goes
    // through the storage provider that holds it, off the UI thread (see
    // `CommandCtx::read_file`). Opening is `type_for` → read → `open_bytes`;
    // saving is `begin_save` → write → `finish_save`.

    /// The document type registered for the extension of `file_name`.
    pub fn type_for(&self, file_name: &str) -> Result<DocumentTypeId, String> {
        let ext = crate::storage::split_file_name(file_name).1.unwrap_or_default();
        self.find_type_by_extension(ext)
            .map(|def| def.id.clone())
            .ok_or_else(|| format!("No document type is registered for the .{ext} extension"))
    }

    /// A document's content as its type's file format.
    pub fn encode(&self, id: DocumentId) -> Result<Vec<u8>, String> {
        let doc = self.get(id).ok_or_else(|| format!("No such document: {id:?}"))?;
        let def = self
            .type_of(&doc.type_id)
            .ok_or_else(|| format!("Unregistered document type: {}", doc.type_id))?;
        let bytes = (def.serialize)(doc.content.as_ref())?;
        // A file stamped with any other version would be misread when it is opened again.
        if let Some(format) = &def.format {
            let written = (format.version_of)(&bytes)?;
            if written != format.current() {
                return Err(format!(
                    "Document type {} wrote file format {written} instead of {}; \
                     the document was not saved",
                    doc.type_id,
                    format.current()
                ));
            }
        }
        Ok(bytes)
    }

    /// Decode `bytes` as a document of `type_id` and add it, clean, upgrading them first if
    /// they are in an older file format.
    /// `location` is the file they were read from; None leaves the document
    /// without a file, so its first save asks where to put it.
    pub fn open_bytes(
        &mut self,
        type_id: &DocumentTypeId,
        title: &str,
        location: Option<Location>,
        bytes: &[u8],
    ) -> Result<DocumentId, String> {
        let (mut content, upgraded_from) = self.decode_bytes(type_id, title, bytes)?;
        if let (Some(on_open), Some(location)) =
            (self.type_of(type_id).and_then(|def| def.on_open), location.as_ref())
        {
            on_open(content.as_mut(), location);
        }
        Ok(self.push(
            type_id.clone(),
            title.to_string(),
            location,
            upgraded_from,
            content,
        ))
    }

    /// Decode `bytes` through the type's format upgrade and deserializer.
    fn decode_bytes(
        &self,
        type_id: &DocumentTypeId,
        title: &str,
        bytes: &[u8],
    ) -> Result<(Box<dyn DocumentContent>, Option<u32>), String> {
        let def = self
            .type_of(type_id)
            .ok_or_else(|| format!("Unregistered document type: {type_id}"))?;
        let (bytes, upgraded_from) = match &def.format {
            Some(format) => format.upgrade(title, bytes)?,
            None => (Cow::Borrowed(bytes), None),
        };
        let content = (def.deserialize)(&bytes)?;
        Ok((content, upgraded_from))
    }

    /// Replace a document's content with the bytes of its file again
    /// (Revert to Saved): the file is decoded through the same upgrade path
    /// as an open, the undo history is dropped, and the document is clean.
    pub fn revert_bytes(&mut self, id: DocumentId, bytes: &[u8]) -> Result<(), String> {
        let type_id = self
            .get(id)
            .ok_or_else(|| format!("No such document: {id:?}"))?
            .type_id
            .clone();
        let title = self.get(id).map(|doc| doc.title.clone()).unwrap_or_default();
        let (mut content, upgraded_from) = self.decode_bytes(&type_id, &title, bytes)?;
        if let Some(location) = self.get(id).and_then(|doc| doc.location.clone()) {
            if let Some(on_open) = self.type_of(&type_id).and_then(|def| def.on_open) {
                on_open(content.as_mut(), &location);
            }
        }
        let doc = self
            .get_mut(id)
            .ok_or_else(|| format!("No such document: {id:?}"))?;
        doc.content = content;
        doc.upgraded_from = upgraded_from;
        doc.history.clear();
        doc.history_pos = 0;
        doc.dirty = false;
        doc.revision += 1;
        Ok(())
    }

    /// Encode a document to save it to `target`, or to its own file when
    /// `target` is None. Write the bytes to the returned save's location, then
    /// hand the save and the write's outcome to [`Self::finish_save`]. One
    /// save per document is in flight at a time, so writes can't land out of
    /// order.
    pub fn begin_save(
        &mut self,
        id: DocumentId,
        target: Option<Location>,
    ) -> Result<(PendingSave, Vec<u8>), String> {
        let is_save_as = target.is_some();
        let (location, revision, keep_old_at, prepare, expected_stamp, read_only) = {
            let doc = self.get(id).ok_or_else(|| format!("No such document: {id:?}"))?;
            if doc.saving {
                return Err(format!("Document \"{}\" is already being saved", doc.title));
            }
            if doc.read_only && !is_save_as {
                return Err(format!(
                    "Document \"{}\" is read-only; use Save As",
                    doc.title
                ));
            }
            let location = target
                .or_else(|| doc.location.clone())
                .ok_or_else(|| format!("Document \"{}\" has no file yet; use Save As", doc.title))?;
            let revision = doc.revision;
            let keep_old_at = doc
                .upgraded_from
                .filter(|_| doc.location.as_ref() == Some(&location))
                .map(|version| location.tagged(&format!("v{version}")));
            let prepare = self.type_of(&doc.type_id).and_then(|def| def.prepare_save);
            (
                location,
                revision,
                keep_old_at,
                prepare,
                doc.file_stamp.clone(),
                doc.read_only,
            )
        };
        if let Some(prepare) = prepare {
            if let Some(doc) = self.get_mut(id) {
                prepare(doc.content.as_mut());
            }
        }
        let bytes = self.encode(id)?;
        let written_stamp = crate::storage::FileStamp::from_bytes(&bytes, read_only && !is_save_as);
        let save = PendingSave {
            doc: id,
            location,
            keep_old_at,
            revision,
            expected_stamp,
            written_stamp,
            written_bytes: bytes.clone(),
        };
        self.get_mut(id).expect("checked above").saving = true;
        Ok((save, bytes))
    }

    /// Record how a save from [`Self::begin_save`] ended. On success the
    /// document lives at the save's location (a new location renames it after
    /// the file); it is clean unless it was edited while the write ran.
    pub fn finish_save(
        &mut self,
        save: PendingSave,
        written: Result<(), String>,
    ) -> Result<Location, String> {
        let type_id = self
            .get(save.doc)
            .ok_or_else(|| {
                format!(
                    "The document was closed; the result of saving to {} was discarded",
                    save.location
                )
            })?
            .type_id
            .clone();
        let on_saved = self.type_of(&type_id).and_then(|def| def.on_saved);
        let doc = self
            .get_mut(save.doc)
            .ok_or_else(|| {
                format!(
                    "The document was closed; the result of saving to {} was discarded",
                    save.location
                )
            })?;
        doc.saving = false;
        written?;
        doc.file_stamp = Some(save.written_stamp.clone());
        doc.read_only = save.written_stamp.read_only;
        doc.upgraded_from = None;
        if doc.location.as_ref() != Some(&save.location) {
            let stem = save.location.file_stem();
            if !stem.is_empty() {
                doc.title = stem.to_string();
            }
            doc.location = Some(save.location.clone());
        }
        if doc.revision == save.revision {
            doc.dirty = false;
        }
        if let Some(on_saved) = on_saved {
            on_saved(doc.content.as_mut(), &save.location, &save.written_bytes);
        }
        Ok(save.location)
    }
}

/// A save started by [`DocumentService::begin_save`].
#[derive(Debug)]
pub struct PendingSave {
    pub doc: DocumentId,
    /// Where the bytes go.
    pub location: Location,
    /// Where to copy the file being replaced before writing, when this is the first save over
    /// a file in an older format: that copy is what older builds can still open, and the way
    /// back should an upgrade step turn out wrong.
    pub keep_old_at: Option<Location>,
    /// The file's stamp when the save began: the conflict guard compares the
    /// file on disk against this before writing.
    pub expected_stamp: Option<crate::storage::FileStamp>,
    /// The stamp of the bytes this save writes (content digest, read-only).
    pub written_stamp: crate::storage::FileStamp,
    /// The bytes written, kept for the domain's `on_saved` hook.
    pub written_bytes: Vec<u8>,
    /// The revision that was encoded.
    revision: u64,
}

/// How a checked save ended: written, or refused because the file on disk
/// changed since the document last read or wrote it.
pub enum SaveOutcome {
    /// The bytes were written and the document now lives at this location.
    Saved(Location),
    /// The file changed outside the document. Nothing was written; the save
    /// and its bytes are handed back so the user can overwrite, save a copy,
    /// or cancel.
    Conflict {
        /// The save that was refused.
        save: Box<PendingSave>,
        /// The bytes that were about to be written.
        bytes: Vec<u8>,
        /// The file's current stamp.
        current: crate::storage::FileStamp,
    },
}

impl Default for DocumentService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct Text(String);

    fn service() -> (DocumentService, DocumentId) {
        let mut docs = DocumentService::new();
        docs.register_type(DocumentTypeDef {
            id: DocumentTypeId::new("test.text"),
            title: "Text".into(),
            extensions: vec!["txt".into()],
            create_default: || Box::new(Text(String::new())),
            serialize: |c| Ok(c.as_any().downcast_ref::<Text>().unwrap().0.clone().into_bytes()),
            deserialize: |b| Ok(Box::new(Text(String::from_utf8_lossy(b).into_owned()))),
            format: None,
            open_view: None,
            undo_hooks: None,
            prepare_save: None,
            on_saved: None,
            on_open: None,
            source: None,
        })
        .unwrap();
        let id = docs.create(&DocumentTypeId::new("test.text"), "Untitled").unwrap();
        docs.edit::<Text>(id, "type", true, |t| t.0 = "hello".into()).unwrap();
        (docs, id)
    }

    /// Files are `v<N>:<text>`; versions 1 to 3 are readable, and each upgrade step marks the
    /// text so a test can see which steps ran.
    fn split(bytes: &[u8]) -> Result<(u32, String), String> {
        let text = String::from_utf8_lossy(bytes);
        let (version, body) = text.split_once(':').ok_or("no version")?;
        let version = version.strip_prefix('v').ok_or("no version")?;
        Ok((version.parse().map_err(|_| "bad version")?, body.to_string()))
    }

    fn step(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
        let (version, body) = split(&bytes)?;
        if body == "broken" {
            return Err("cannot convert this".to_string());
        }
        Ok(format!("v{}:{body}+{}", version + 1, version + 1).into_bytes())
    }

    const FORMAT: DocumentFormat = DocumentFormat {
        oldest: 1,
        upgrades: &[step, step],
        version_of: |bytes| split(bytes).map(|(version, _)| version),
    };

    /// A document type using `FORMAT`, writing the given version.
    fn versioned(writes: fn(&dyn DocumentContent) -> Result<Vec<u8>, String>) -> DocumentService {
        let mut docs = DocumentService::new();
        docs.register_type(DocumentTypeDef {
            id: DocumentTypeId::new("test.versioned"),
            title: "Versioned".into(),
            extensions: vec!["ver".into()],
            create_default: || Box::new(Text(String::new())),
            serialize: writes,
            deserialize: |b| Ok(Box::new(Text(split(b)?.1))),
            format: Some(FORMAT),
            open_view: None,
            undo_hooks: None,
            prepare_save: None,
            on_saved: None,
            on_open: None,
            source: None,
        })
        .unwrap();
        docs
    }

    fn writes_current(content: &dyn DocumentContent) -> Result<Vec<u8>, String> {
        let text = &content.as_any().downcast_ref::<Text>().unwrap().0;
        Ok(format!("v3:{text}").into_bytes())
    }

    fn open(docs: &mut DocumentService, bytes: &[u8]) -> Result<DocumentId, String> {
        let location = Location::new("mem", "dir/a.ver");
        docs.open_bytes(&DocumentTypeId::new("test.versioned"), "a", Some(location), bytes)
    }

    fn text_of(docs: &DocumentService, id: DocumentId) -> String {
        docs.read::<Text, _>(id, |t| t.0.clone()).unwrap()
    }

    #[test]
    fn a_save_moves_the_document_to_its_file_and_cleans_it() {
        let (mut docs, id) = service();
        assert!(docs.begin_save(id, None).is_err(), "no file yet: save-as is needed");

        let target = Location::new("mem", "dir/note.txt");
        let (save, bytes) = docs.begin_save(id, Some(target.clone())).unwrap();
        assert_eq!(bytes, b"hello");
        assert!(docs.begin_save(id, None).is_err(), "one save in flight at a time");
        assert_eq!(docs.finish_save(save, Ok(())), Ok(target.clone()));

        let doc = docs.get(id).unwrap();
        assert_eq!(doc.title, "note");
        assert_eq!(doc.location.as_ref(), Some(&target));
        assert!(!doc.dirty);
    }

    #[test]
    fn an_edit_during_the_write_keeps_the_document_dirty() {
        let (mut docs, id) = service();
        let (save, _) = docs.begin_save(id, Some(Location::new("mem", "a.txt"))).unwrap();
        docs.edit::<Text>(id, "more", true, |t| t.0.push('!')).unwrap();
        docs.finish_save(save, Ok(())).unwrap();
        assert!(docs.get(id).unwrap().dirty);
    }

    #[test]
    fn a_failed_write_changes_nothing_but_allows_another_save() {
        let (mut docs, id) = service();
        let (save, _) = docs.begin_save(id, Some(Location::new("mem", "a.txt"))).unwrap();
        assert!(docs.finish_save(save, Err("disk full".into())).is_err());
        let doc = docs.get(id).unwrap();
        assert_eq!(doc.title, "Untitled");
        assert!(doc.location.is_none() && doc.dirty);
        assert!(docs.begin_save(id, Some(Location::new("mem", "a.txt"))).is_ok());
    }

    #[test]
    fn opening_picks_the_type_by_extension() {
        let (mut docs, _) = service();
        let location = Location::new("mem", "b.TXT");
        let type_id = docs.type_for(location.file_name()).unwrap();
        let id = docs
            .open_bytes(&type_id, location.file_stem(), Some(location.clone()), b"x")
            .unwrap();
        assert_eq!(docs.read::<Text, _>(id, |t| t.0.clone()).as_deref(), Some("x"));
        assert!(docs.type_for("c.bin").is_err());
    }

    #[test]
    fn a_registered_stable_id_reaches_the_document() {
        let (mut docs, _) = service();
        docs.register_stable_id(DocumentTypeId::new("test.text"), |_| {
            Some("stable-1".to_string())
        });
        let id = docs
            .create(&DocumentTypeId::new("test.text"), "stable")
            .unwrap();
        assert_eq!(
            docs.get(id).unwrap().stable_id.as_deref(),
            Some("stable-1")
        );
    }

    #[test]
    fn a_view_ref_encodes_and_decodes() {
        let view_ref = ViewRef {
            document: Some(DocumentRef {
                stable_id: Some("doc-1".to_string()),
                type_id: DocumentTypeId::new("rcad.model"),
                title: "支架".to_string(),
                location: Some(Location::new("local", "/tmp/a.rcad")),
            }),
            view: ViewTypeId::new("rcad.view3d"),
            state: Some(serde_json::json!({ "camera": [1.0, 2.0, 3.0] })),
        };
        let link = view_ref.encode("creator").expect("encode");
        assert!(link.starts_with("creator://view/"), "{link}");
        let (scheme, decoded) = ViewRef::decode(&link).expect("decode");
        assert_eq!(scheme, "creator");
        assert_eq!(decoded.view, view_ref.view);
        let document = decoded.document.expect("document");
        assert_eq!(document.stable_id.as_deref(), Some("doc-1"));
        assert_eq!(document.title, "支架");
        assert_eq!(document.location.expect("location").key, "/tmp/a.rcad");
        assert_eq!(decoded.state, view_ref.state);
    }

    #[test]
    fn a_bad_view_link_is_rejected() {
        assert!(ViewRef::decode("creator://nope/").is_err());
        assert!(ViewRef::decode("not-a-link").is_err());
        assert!(ViewRef::decode("creator://view/%ZZ").is_err());
    }

    #[test]
    fn an_older_file_runs_only_the_steps_it_needs() {
        let mut docs = versioned(writes_current);
        assert_eq!(FORMAT.current(), 3);

        let from_1 = open(&mut docs, b"v1:x").unwrap();
        assert_eq!(text_of(&docs, from_1), "x+2+3");
        assert_eq!(docs.get(from_1).unwrap().upgraded_from, Some(1));
        assert!(!docs.get(from_1).unwrap().dirty, "opening is not an edit");

        let from_2 = open(&mut docs, b"v2:x").unwrap();
        assert_eq!(text_of(&docs, from_2), "x+3");
        assert_eq!(docs.get(from_2).unwrap().upgraded_from, Some(2));

        let current = open(&mut docs, b"v3:x").unwrap();
        assert_eq!(text_of(&docs, current), "x");
        assert_eq!(docs.get(current).unwrap().upgraded_from, None);
    }

    #[test]
    fn a_file_this_build_cannot_read_is_refused_with_the_reason() {
        let mut docs = versioned(writes_current);

        let newer = open(&mut docs, b"v4:x").unwrap_err();
        assert!(newer.contains("\"a\"") && newer.contains("format 4"), "{newer}");
        assert!(newer.contains("update the application"), "{newer}");

        let older = open(&mut docs, b"v0:x").unwrap_err();
        assert!(older.contains("no longer reads"), "{older}");

        let failing = open(&mut docs, b"v2:broken").unwrap_err();
        assert!(failing.contains("from file format 2"), "{failing}");
        assert!(failing.contains("cannot convert this"), "{failing}");

        assert!(open(&mut docs, b"garbage").is_err());
        assert_eq!(docs.docs().count(), 0);
    }

    #[test]
    fn the_first_save_over_an_upgraded_file_keeps_the_old_one() {
        let mut docs = versioned(writes_current);
        let id = open(&mut docs, b"v1:x").unwrap();

        let (save, bytes) = docs.begin_save(id, None).unwrap();
        assert_eq!(bytes, b"v3:x+2+3");
        assert_eq!(save.keep_old_at, Some(Location::new("mem", "dir/a.v1.ver")));
        docs.finish_save(save, Ok(())).unwrap();
        assert_eq!(docs.get(id).unwrap().upgraded_from, None);

        let (save, _) = docs.begin_save(id, None).unwrap();
        assert_eq!(save.keep_old_at, None, "the file is in the current format now");
    }

    #[test]
    fn a_failed_save_still_keeps_the_old_file_on_the_next_try() {
        let mut docs = versioned(writes_current);
        let id = open(&mut docs, b"v2:x").unwrap();

        let (save, _) = docs.begin_save(id, None).unwrap();
        assert!(docs.finish_save(save, Err("disk full".into())).is_err());
        assert_eq!(docs.get(id).unwrap().upgraded_from, Some(2));

        let (save, _) = docs.begin_save(id, None).unwrap();
        assert_eq!(save.keep_old_at, Some(Location::new("mem", "dir/a.v2.ver")));
    }

    #[test]
    fn saving_elsewhere_leaves_nothing_to_keep() {
        let mut docs = versioned(writes_current);
        let id = open(&mut docs, b"v1:x").unwrap();

        let (save, _) = docs.begin_save(id, Some(Location::new("mem", "dir/b.ver"))).unwrap();
        assert_eq!(save.keep_old_at, None, "the old file is not being replaced");
        docs.finish_save(save, Ok(())).unwrap();

        let doc = docs.get(id).unwrap();
        assert_eq!(doc.location, Some(Location::new("mem", "dir/b.ver")));
        assert_eq!(doc.upgraded_from, None, "the document's file is current now");
    }

    #[test]
    fn a_document_that_writes_the_wrong_version_is_not_saved() {
        let mut docs = versioned(|_| Ok(b"v2:stale".to_vec()));
        let id = open(&mut docs, b"v3:x").unwrap();
        let error = docs.begin_save(id, None).unwrap_err();
        assert!(error.contains("wrote file format 2 instead of 3"), "{error}");
        assert!(docs.begin_save(id, None).is_err(), "and no save was left in flight");
        assert!(!docs.get(id).unwrap().saving);
    }

    #[test]
    fn on_saved_runs_after_a_successful_save() {
        use std::sync::Mutex;
        static SAVED: Mutex<Vec<(String, Vec<u8>)>> = Mutex::new(Vec::new());
        fn record_saved(
            _content: &mut dyn DocumentContent,
            location: &Location,
            bytes: &[u8],
        ) {
            SAVED
                .lock()
                .unwrap()
                .push((location.key.clone(), bytes.to_vec()));
        }
        SAVED.lock().unwrap().clear();
        let mut docs = DocumentService::new();
        docs.register_type(DocumentTypeDef {
            id: DocumentTypeId::new("test.saved"),
            title: "Saved".into(),
            extensions: vec!["saved".into()],
            create_default: || Box::new(Text("hello".into())),
            serialize: |c| Ok(c.as_any().downcast_ref::<Text>().unwrap().0.clone().into_bytes()),
            deserialize: |b| Ok(Box::new(Text(String::from_utf8_lossy(b).into_owned()))),
            format: None,
            open_view: None,
            undo_hooks: None,
            prepare_save: None,
            on_saved: Some(record_saved),
            on_open: None,
            source: None,
        })
        .unwrap();
        let id = docs
            .create(&DocumentTypeId::new("test.saved"), "s")
            .unwrap();
        let (save, _) = docs
            .begin_save(id, Some(Location::new("mem", "s.saved")))
            .unwrap();
        docs.finish_save(save, Ok(())).unwrap();
        let saved = SAVED.lock().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].0, "s.saved");
        assert_eq!(saved[0].1, b"hello");
    }

    #[test]
    fn prepare_save_runs_before_the_bytes_are_encoded() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static PREPARED: AtomicUsize = AtomicUsize::new(0);
        let mut docs = DocumentService::new();
        docs.register_type(DocumentTypeDef {
            id: DocumentTypeId::new("test.prepared"),
            title: "Prepared".into(),
            extensions: vec!["prep".into()],
            create_default: || Box::new(Text(String::new())),
            serialize: |c| Ok(c.as_any().downcast_ref::<Text>().unwrap().0.clone().into_bytes()),
            deserialize: |b| Ok(Box::new(Text(String::from_utf8_lossy(b).into_owned()))),
            format: None,
            open_view: None,
            undo_hooks: None,
            prepare_save: Some(|_| {
                PREPARED.fetch_add(1, Ordering::SeqCst);
            }),
            on_saved: None,
            on_open: None,
            source: None,
        })
        .unwrap();
        let id = docs
            .create(&DocumentTypeId::new("test.prepared"), "p")
            .unwrap();
        let (save, _) = docs
            .begin_save(id, Some(Location::new("mem", "p.prep")))
            .unwrap();
        assert_eq!(PREPARED.load(Ordering::SeqCst), 1);
        docs.finish_save(save, Ok(())).unwrap();
    }

    #[test]
    fn finding_a_document_by_location_uses_file_identity() {
        let dir = std::env::temp_dir().join(format!(
            "rcad_doc_identity_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, b"x").unwrap();
        let (mut docs, _) = service();
        let location = Location::local(&file);
        let id = docs
            .open_bytes(
                &DocumentTypeId::new("test.text"),
                "a",
                Some(location.clone()),
                b"x",
            )
            .unwrap();
        assert_eq!(docs.find_by_location(&location), Some(id));
        let alias = Location::local(dir.join(".").join("a.txt"));
        assert_eq!(docs.find_by_location(&alias), Some(id));
        assert_eq!(
            docs.find_by_location(&Location::local(dir.join("b.txt"))),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_a_document_removes_it_and_moves_the_active_one() {
        let (mut docs, first) = service();
        docs.set_active(Some(first));
        let second = docs
            .create(&DocumentTypeId::new("test.text"), "second")
            .unwrap();
        docs.set_active(Some(first));
        let closed = docs.close(first).expect("close");
        assert_eq!(closed.id, first);
        assert!(docs.get(first).is_none());
        assert_eq!(docs.active_id(), Some(second));
    }
}

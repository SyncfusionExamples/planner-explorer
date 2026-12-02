// SPDX-License-Identifier: Apache-2.0
//! The Planner Explorer additions to `PlannerRepo`: rule 4.1 item creation, approval by id, the done filter and
//! one attachment API for items and specs.

use crate::attachments::{self, AttachmentStore, FolderStore};
use crate::planning::{self, ItemFilter, NewItemResult, NewItemTarget};
use crate::{scan, spec, util, PlannerRepo};
use crate::model::*;
use std::fs;
use std::path::{Path, PathBuf};

/// An attachment just added, with the link to insert into the Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct AddedAttachment {
    pub info: AttachmentInfo,
    /// Relative to the item's README.md or the spec.md: `images/x.png`, `spec-assets/attachments/r.pdf`.
    pub link: String,
    /// `![](link)` for images, `[name](link)` for other files.
    pub markdown: String,
    pub absolute_path: String,
}

impl PlannerRepo {
    pub(crate) fn all_ids_pub(&self) -> Vec<String> {
        self.all_ids().into_iter().map(|(id, _, _)| id).collect()
    }

    fn is_spec(&self, md: &Path) -> bool {
        planning::is_spec_path(&self.root, md)
    }

    /// The folder attachments of `md` are relative to: the item folder, or `spec-assets/`.
    fn asset_base(&self, md_rel: &str) -> Result<(PathBuf, bool)> {
        let md = self.abs(md_rel)?;
        if self.is_spec(&md) {
            Ok((planning::spec_assets_dir(&md), true))
        } else {
            Ok((self.item_dir(md_rel)?, false))
        }
    }

    fn link_for(&self, is_spec: bool, file: &str) -> String {
        if is_spec {
            format!("{}/{file}", planning::SPEC_ASSETS_DIR)
        } else {
            file.to_string()
        }
    }

    fn added(&self, md_rel: &str, file: String) -> Result<AddedAttachment> {
        let (base, is_spec) = self.asset_base(md_rel)?;
        let list = self.reconcile_attachments(md_rel.to_string())?;
        let info = list.into_iter().find(|a| a.file == file).unwrap_or_else(|| AttachmentInfo {
            kind: attachments::kind_for(&file),
            size: fs::metadata(base.join(&file)).map(|m| m.len()).unwrap_or(0),
            added: util::today(),
            description: String::new(),
            exists: true,
            file: file.clone(),
        });
        let link = self.link_for(is_spec, &file);
        let name = Path::new(&file).file_name().and_then(|n| n.to_str()).unwrap_or(&file).to_string();
        let target = link.replace(' ', "%20");
        let markdown = if info.kind == AttachmentKind::Image { format!("![]({target})") } else { format!("[{name}]({target})") };
        Ok(AddedAttachment { absolute_path: base.join(&file).to_string_lossy().to_string(), info, link, markdown })
    }
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl PlannerRepo {
    /// Rule 4.1: the folder a new item of `item_type` goes in, given the sidebar selection (a folder, item or spec
    /// path relative to the repo root, or None).
    pub fn target_folder_for_new(&self, selection: Option<String>, item_type: ItemType) -> NewItemTarget {
        planning::target_for_new(&self.root, selection.as_deref(), item_type)
    }

    /// Creates an item with rule 4.1, running Set Up and creating the type folder first when needed.
    pub fn create_item_for(&self, item_type: ItemType, title: String, selection: Option<String>) -> Result<NewItemResult> {
        if title.trim().is_empty() {
            return Err(PlannerError::invalid("Give the item a title."));
        }
        let mut target = planning::target_for_new(&self.root, selection.as_deref(), item_type);
        let mut notice = None;
        if target.needs_setup {
            self.initialize(None)?;
            notice = Some("This repo had no .plans folder, so Set Up created spec.md and .plans/ first.".to_string());
            target = planning::target_for_new(&self.root, selection.as_deref(), item_type);
        }
        if !self.abs(&target.folder)?.is_dir() {
            let kind = FolderKind::for_type(item_type);
            self.create_folder(Some(target.plans_folder.clone()), planning::type_dir(item_type).to_string(), Some(kind))?;
        }
        let item = self.create_item(target.folder, item_type, title)?;
        Ok(NewItemResult { item, notice })
    }

    /// Set Up for the repo: `spec.md` and `.plans/` with `features/`, `bugs/` and `tasks/`.
    pub fn set_up(&self) -> Result<InitResult> {
        self.initialize(None)
    }

    /// True when the repo has no `spec.md` or no `.plans/` (and no legacy `plans/`), so the Set Up banner shows.
    pub fn needs_setup(&self) -> bool {
        let t = planning::target_for_new(&self.root, None, ItemType::Feature);
        spec::find(&self.root).is_none() || t.needs_setup
    }

    /// True when the repo still uses `plans/` instead of `.plans/` (the "Move to .plans" banner).
    pub fn uses_legacy_plans(&self) -> bool {
        planning::target_for_new(&self.root, None, ItemType::Feature).legacy
    }

    /// The `spec.md` files of the repo and its components.
    pub fn spec_files(&self) -> Vec<SpecFile> {
        scan::scan(&self.root).specs
    }

    /// The items of a planner folder that pass the filter.
    pub fn items(&self, folder: String, filter: ItemFilter) -> Result<Vec<ItemSummary>> {
        Ok(self.list_items(folder)?.into_iter().filter(|i| filter.keeps(i)).collect())
    }

    /// Every item in every planner folder (each item once), filtered.
    pub fn all_items(&self, filter: ItemFilter) -> Vec<ItemSummary> {
        let folders = scan::scan(&self.root).folders;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for f in folders.iter().filter(|f| f.is_planner) {
            for i in self.list_items(f.rel_path.clone()).unwrap_or_default() {
                if i.folder == f.rel_path && seen.insert(i.md_path.clone()) && filter.keeps(&i) {
                    out.push(i);
                }
            }
        }
        out
    }

    /// The item with this id (any case), if there is one.
    pub fn find_item(&self, id: String) -> Option<ItemSummary> {
        let want = crate::classify::parse_id(&id).map(|i| i.canonical).unwrap_or(id.clone());
        self.all_items(ItemFilter::All).into_iter().find(|i| i.id.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(&want)))
    }

    /// Approves items (by id or Markdown path) for implementation: `approved: yes`, `approved-on: <today>`.
    pub fn approve(&self, ids: Vec<String>) -> Result<Vec<ItemSummary>> {
        self.set_approval_many(ids, true)
    }

    /// Revokes approval: `approved: no`, without `approved-on`.
    pub fn revoke(&self, ids: Vec<String>) -> Result<Vec<ItemSummary>> {
        self.set_approval_many(ids, false)
    }

    /// The Markdown path of an item given its id or path.
    pub fn resolve_item(&self, id_or_path: String) -> Result<String> {
        if id_or_path.ends_with(".md") && self.abs(&id_or_path)?.is_file() {
            return Ok(id_or_path);
        }
        self.find_item(id_or_path.clone())
            .map(|i| i.md_path)
            .ok_or_else(|| PlannerError::not_found(format!("No item has the id “{id_or_path}”.")))
    }

    // ----- attachments of items and specs -----

    /// The attachments of an item or spec, reconciled with the folders on disk (spec 7.2: on open and after
    /// every change). Writes the list back when it changed.
    pub fn reconcile_attachments(&self, md_path: String) -> Result<Vec<AttachmentInfo>> {
        let md = self.abs(&md_path)?;
        if self.is_spec(&md) {
            planning::spec_sync(&md, &util::today())
        } else {
            self.sync_attachments(md_path)
        }
    }

    /// The attachments listed for an item or spec, without changing anything.
    pub fn list_attachments(&self, md_path: String) -> Result<Vec<AttachmentInfo>> {
        let md = self.abs(&md_path)?;
        if self.is_spec(&md) {
            Ok(planning::spec_listed(&md))
        } else {
            self.attachments(md_path)
        }
    }

    /// Copies a file into the item's or spec's `images/` (images) or `attachments/` (everything else); clashes get
    /// `-2`, `-3`… Then reconciles the list.
    pub fn add_attachment(&self, md_path: String, source_path: String) -> Result<AddedAttachment> {
        let (base, _) = self.asset_base(&md_path)?;
        let file = FolderStore.put(&base, Path::new(&source_path), None)?;
        self.added(&md_path, file)
    }

    /// Saves bytes (for example pasted data) as a new attachment named `name`.
    pub fn add_attachment_bytes(&self, md_path: String, name: String, bytes: Vec<u8>) -> Result<AddedAttachment> {
        let (base, _) = self.asset_base(&md_path)?;
        let name = util::safe_file_name(&name);
        let sub = base.join(attachments::subdir_for(attachments::kind_for(&name)));
        fs::create_dir_all(&sub).map_err(|e| PlannerError::io(sub.display(), e))?;
        let dest = util::unique_path(&sub, &name);
        let tmp = sub.join(format!(".{}.planner-tmp", dest.file_name().unwrap().to_string_lossy()));
        fs::write(&tmp, &bytes).map_err(|e| PlannerError::io(tmp.display(), e))?;
        fs::rename(&tmp, &dest).map_err(|e| PlannerError::io(dest.display(), e))?;
        self.added(&md_path, util::rel(&base, &dest))
    }

    /// Saves pasted image data (PNG bytes) as `images/pasted-<yyyyMMdd-HHmmss>.png`.
    pub fn paste_image(&self, md_path: String, png_bytes: Vec<u8>) -> Result<AddedAttachment> {
        self.add_attachment_bytes(md_path, planning::pasted_image_name(), png_bytes)
    }

    /// Deletes an attachment's file and reconciles the list.
    pub fn remove_attachment(&self, md_path: String, file: String) -> Result<Vec<AttachmentInfo>> {
        let (base, _) = self.asset_base(&md_path)?;
        FolderStore.remove(&base, &file)?;
        self.reconcile_attachments(md_path)
    }

    /// True when the item's README.md or the spec.md still links to the attachment.
    pub fn attachment_is_linked(&self, md_path: String, file: String) -> Result<bool> {
        let (_, is_spec) = self.asset_base(&md_path)?;
        let text = util::read(&self.abs(&md_path)?)?;
        Ok(planning::is_linked(&text, &self.link_for(is_spec, &file)))
    }

    /// Renames an attachment (same folder) and updates links to it in the Markdown. Returns the new file path.
    pub fn rename_attachment(&self, md_path: String, file: String, new_name: String) -> Result<String> {
        let (base, is_spec) = self.asset_base(&md_path)?;
        let src = util::resolve(&base, &file)?;
        if !src.is_file() {
            return Err(PlannerError::not_found(format!("“{file}” doesn't exist.")));
        }
        let name = util::safe_file_name(new_name.trim());
        let dest = util::unique_path(src.parent().unwrap(), &name);
        let new_file = util::rel(&base, &dest);
        // Keep the description: read it before the move.
        let description = self.list_attachments(md_path.clone())?.into_iter().find(|a| a.file == file).map(|a| a.description).unwrap_or_default();
        fs::rename(&src, &dest).map_err(|e| PlannerError::io(src.display(), e))?;
        let md = self.abs(&md_path)?;
        let text = util::read(&md)?;
        let renamed = planning::rename_links(&text, &self.link_for(is_spec, &file), &self.link_for(is_spec, &new_file));
        if renamed != text {
            util::write_atomic(&md, &renamed)?;
        }
        self.reconcile_attachments(md_path.clone())?;
        if !description.is_empty() {
            self.set_attachment_description(md_path, new_file.clone(), description)?;
        }
        Ok(new_file)
    }

    /// Sets an attachment's description.
    pub fn set_attachment_description(&self, md_path: String, file: String, description: String) -> Result<()> {
        let md = self.abs(&md_path)?;
        if self.is_spec(&md) {
            planning::spec_set_description(&md, &file, &description)
        } else {
            let text = util::read(&md)?;
            let new = attachments::set_description(md.parent().unwrap_or(&self.root), &text, &file, &description)?;
            util::write_atomic(&md, &new)
        }
    }

    /// The link to an attachment from its Markdown file.
    pub fn attachment_link(&self, md_path: String, file: String) -> Result<String> {
        let (_, is_spec) = self.asset_base(&md_path)?;
        Ok(self.link_for(is_spec, &file))
    }

    /// The absolute path of an attachment.
    pub fn attachment_path(&self, md_path: String, file: String) -> Result<String> {
        let (base, _) = self.asset_base(&md_path)?;
        Ok(util::resolve(&base, &file)?.to_string_lossy().to_string())
    }

    /// True when `md_path` is a spec (its attachments live in `spec-assets/`).
    pub fn is_spec_file(&self, md_path: String) -> bool {
        self.abs(&md_path).map(|p| self.is_spec(&p)).unwrap_or(false)
    }

    /// Reads a text file of the repo (for editors).
    pub fn read_text(&self, md_path: String) -> Result<String> {
        util::read(&self.abs(&md_path)?)
    }

    /// Writes a text file of the repo atomically (for editors).
    pub fn write_text(&self, md_path: String, text: String) -> Result<()> {
        util::write_atomic(&self.abs(&md_path)?, &text)
    }

    /// The absolute path of a repo-relative path.
    pub fn absolute(&self, rel_path: String) -> Result<String> {
        Ok(self.abs(&rel_path)?.to_string_lossy().to_string())
    }
}

impl PlannerRepo {
    fn set_approval_many(&self, ids: Vec<String>, approved: bool) -> Result<Vec<ItemSummary>> {
        let mut out = Vec::new();
        for id in ids {
            let md = self.resolve_item(id)?;
            out.push(self.set_approved(md, approved)?);
        }
        Ok(out)
    }
}

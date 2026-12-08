//! Structural AST extraction and diffing for `.tmt` notes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use tomet_ast::{
    Attribute, Block, Document, ElementView, EntryKey, Inline, PlainValue, Tuple, Value,
    softbreak_join,
};
use tomet_semantics::{ElementKind, heading_level, link_target_of, path_target_of};
use tomet_tree::{Node, Place, Visit};

use super::line::LineDiff;

/// A heading extracted from a `.tmt` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadingInfo {
    /// Heading nesting level (`1` for `=`, `2` for `==`, etc.).
    pub level: usize,
    /// Plain-text title of the heading.
    pub title: String,
    /// Optional `#(id)` attached to the heading.
    pub id: Option<String>,
}

/// A structural heading change between two versions of a `.tmt` note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadingChange {
    /// A new heading was added.
    Added {
        /// Heading level.
        level: usize,
        /// Heading title.
        title: String,
    },
    /// An existing heading was removed.
    Removed {
        /// Heading level.
        level: usize,
        /// Heading title.
        title: String,
    },
    /// An existing heading moved to a different relative position in the document.
    Moved {
        /// Heading level.
        level: usize,
        /// Heading title.
        title: String,
        /// 0-based index among headings in the older version.
        from_index: usize,
        /// 0-based index among headings in the newer version.
        to_index: usize,
    },
    /// A heading was renamed and/or changed level in place (or via matching `#(id)`).
    Renamed {
        /// Level in the older version.
        from_level: usize,
        /// Level in the newer version.
        to_level: usize,
        /// Title in the older version.
        from_title: String,
        /// Title in the newer version.
        to_title: String,
    },
}

/// Kind of link-bearing element in a `.tmt` note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LinkKind {
    /// `@link(...)`
    Link,
    /// `@embed(...)`
    Embed,
    /// `@file(...)`
    File,
    /// `@dir(...)`
    Dir,
}

impl LinkKind {
    /// Human-readable label for this link kind.
    pub fn as_str(self) -> &'static str {
        match self {
            LinkKind::Link => "link",
            LinkKind::Embed => "embed",
            LinkKind::File => "file",
            LinkKind::Dir => "dir",
        }
    }
}

/// A link-bearing element extracted from a `.tmt` note.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LinkInfo {
    /// Kind of element (`link`, `embed`, `file`, or `dir`).
    pub kind: LinkKind,
    /// Target string carried by the element.
    pub target: String,
}

/// A link change between two versions of a `.tmt` note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkChange {
    /// A link was added.
    Added(LinkInfo),
    /// A link was removed.
    Removed(LinkInfo),
}

/// A document metadata or header-declaration change between two `.tmt` versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetadataChange {
    /// A metadata key or header declaration was added.
    Added {
        /// Key name (for example `"::id"` or `"::meta.author"`).
        key: String,
        /// Formatted value.
        value: String,
    },
    /// A metadata key or header declaration was removed.
    Removed {
        /// Key name.
        key: String,
        /// Formatted previous value.
        value: String,
    },
    /// A metadata key or header declaration changed value.
    Changed {
        /// Key name.
        key: String,
        /// Previous value.
        old_value: String,
        /// New value.
        new_value: String,
    },
}

/// Node-level structural diff of a parsed `.tmt` note, paired with its line diff.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StructuralDiff {
    /// Changes to header declarations (`::id`, `::kind`, `::version`, `::meta`, etc.).
    pub metadata: Vec<MetadataChange>,
    /// Changes to headings (`=[...]`, `@heading(...)`).
    pub headings: Vec<HeadingChange>,
    /// Changes to `@link`, `@embed`, `@file`, and `@dir` elements.
    pub links: Vec<LinkChange>,
    /// Underlying line-by-line diff (captures prose changes alongside structure).
    pub line_diff: LineDiff,
}

impl StructuralDiff {
    /// Returns `true` when any metadata, heading, or link changed.
    pub fn has_structural_changes(&self) -> bool {
        !self.metadata.is_empty() || !self.headings.is_empty() || !self.links.is_empty()
    }

    /// Returns `true` when neither structural elements nor lines changed.
    pub fn is_empty(&self) -> bool {
        !self.has_structural_changes() && self.line_diff.is_empty()
    }
}

/// Computes a structural diff between two parsed `.tmt` documents and their raw text.
pub(crate) fn diff_tomet_files(
    old_file: &Document,
    new_file: &Document,
    old_src: &str,
    new_src: &str,
) -> StructuralDiff {
    let old_meta = extract_metadata(old_file);
    let new_meta = extract_metadata(new_file);
    let metadata = diff_metadata(&old_meta, &new_meta);

    let old_struct = extract_body_structure(old_file);
    let new_struct = extract_body_structure(new_file);
    let headings = diff_headings(&old_struct.headings, &new_struct.headings);
    let links = diff_links(&old_struct.links, &new_struct.links);

    let line_diff = LineDiff::compute(old_src, new_src);

    StructuralDiff {
        metadata,
        headings,
        links,
        line_diff,
    }
}

#[derive(Default)]
struct BodyStructure {
    headings: Vec<HeadingInfo>,
    links: Vec<LinkInfo>,
}

fn extract_body_structure(file: &Document) -> BodyStructure {
    let mut out = BodyStructure::default();

    let _ = tomet_tree::walk(file, &mut |node, place| {
        if place == Place::Connect {
            return Visit::<()>::Skip;
        }

        if let Node::Block(Block::Section(section)) = node {
            out.headings.push(HeadingInfo {
                level: section.level,
                title: inlines_to_plain(&section.title).trim().to_owned(),
                id: section.id.as_ref().map(|id| id.0.clone()),
            });
        }

        if let Some(view) = node.element_view() {
            if let Some(level) = heading_level(view) {
                let title = view
                    .content
                    .map(blocks_to_plain)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                out.headings.push(HeadingInfo {
                    level: usize::from(level),
                    title,
                    id: view.id.map(|id| id.0.clone()),
                });
            }

            if let Some((kind, target)) = link_target_of(view).or_else(|| path_target_of(view))
                && let Some(link_kind) = match kind {
                    ElementKind::Link => Some(LinkKind::Link),
                    ElementKind::Embed => Some(LinkKind::Embed),
                    ElementKind::File => Some(LinkKind::File),
                    ElementKind::Dir => Some(LinkKind::Dir),
                    _ => None,
                }
            {
                out.links.push(LinkInfo {
                    kind: link_kind,
                    target,
                });
            }
        }

        Visit::Descend
    });

    out
}

fn extract_metadata(file: &Document) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();

    if let Some(id) = tomet_attribute::document_id(file) {
        map.insert("::id".to_owned(), id);
    }
    if let Some(kind) = tomet_attribute::document_kind(file) {
        let formatted = match tomet_attribute::document_kind_version(file) {
            Some(ver) => format!("{kind} ({ver})"),
            None => kind,
        };
        map.insert("::kind".to_owned(), formatted);
    }
    if let Some(version) = tomet_attribute::document_version(file) {
        map.insert("::version".to_owned(), version);
    }
    if let Some(Value::Tuple(tuple)) = tomet_attribute::document_meta(file) {
        if tuple.is_empty() {
            map.insert("::meta".to_owned(), "()".to_owned());
        } else {
            for (idx, entry) in (&tuple).into_iter().enumerate() {
                let key = match entry.key() {
                    Some(EntryKey::Name(name)) => format!("::meta.{name}"),
                    Some(EntryKey::TypeSlot(_)) => format!("::meta.{idx}"),
                    None => format!("::meta.{idx}"),
                };
                map.insert(key, format_value(entry.value()));
            }
        }
    }

    let mut extra_counts: HashMap<String, usize> = HashMap::new();
    for decl in &file.header {
        if decl.name.is_bare()
            && matches!(decl.name.name.as_str(), "id" | "kind" | "version" | "meta")
        {
            continue;
        }
        let base = format!("::{}", decl.name);
        let count = extra_counts.entry(base.clone()).or_insert(0);
        let key = if *count == 0 {
            base
        } else {
            format!("{base}[{count}]")
        };
        *count += 1;
        map.insert(key, format_attribute_payload(decl));
    }

    map
}

fn format_attribute_payload(decl: &Attribute) -> String {
    let mut parts = Vec::new();
    if let Some(args) = &decl.data.args {
        parts.push(format!("({})", format_tuple_contents(args)));
    }
    if let Some(group) = &decl.data.meta {
        let items: Vec<String> = group
            .0
            .iter()
            .map(|entry| match entry {
                tomet_ast::Entry::Pair(key, value) => format!("{key}: {}", format_value(value)),
                tomet_ast::Entry::Element(el) => format!("@{}", el.name),
                tomet_ast::Entry::Hole(_) => "<?>".to_owned(),
            })
            .collect();
        parts.push(format!("{{{}}}", items.join(", ")));
    }
    if let Some(content) = &decl.content {
        parts.push(format!("[{}]", blocks_to_plain(content).trim()));
    }
    if let Some(id) = &decl.id {
        parts.push(format!("#({})", id.0));
    }
    if parts.is_empty() {
        "()".to_owned()
    } else {
        parts.join("")
    }
}

fn diff_metadata(
    old: &BTreeMap<String, String>,
    new: &BTreeMap<String, String>,
) -> Vec<MetadataChange> {
    let mut changes = Vec::new();

    for (key, old_val) in old {
        match new.get(key) {
            None => changes.push(MetadataChange::Removed {
                key: key.clone(),
                value: old_val.clone(),
            }),
            Some(new_val) if new_val != old_val => changes.push(MetadataChange::Changed {
                key: key.clone(),
                old_value: old_val.clone(),
                new_value: new_val.clone(),
            }),
            Some(_) => {}
        }
    }

    for (key, new_val) in new {
        if !old.contains_key(key) {
            changes.push(MetadataChange::Added {
                key: key.clone(),
                value: new_val.clone(),
            });
        }
    }

    changes
}

fn diff_headings(old: &[HeadingInfo], new: &[HeadingInfo]) -> Vec<HeadingChange> {
    let mut old_matched: Vec<Option<usize>> = vec![None; old.len()];
    let mut new_used = vec![false; new.len()];

    // 1. Exact matches in order (matching level + title, preferring same id when present).
    for (oi, oh) in old.iter().enumerate() {
        let candidate = new
            .iter()
            .enumerate()
            .find(|(ni, nh)| {
                !new_used[*ni]
                    && nh.level == oh.level
                    && nh.title == oh.title
                    && (oh.id.is_none() || nh.id == oh.id)
            })
            .or_else(|| {
                new.iter()
                    .enumerate()
                    .find(|(ni, nh)| !new_used[*ni] && nh.level == oh.level && nh.title == oh.title)
            });

        if let Some((ni, _)) = candidate {
            old_matched[oi] = Some(ni);
            new_used[ni] = true;
        }
    }

    // 2. Compute LIS of matched `new` indices to find headings whose relative order held steady.
    let matched_pairs: Vec<(usize, usize)> = old_matched
        .iter()
        .enumerate()
        .filter_map(|(oi, maybe_ni)| maybe_ni.map(|ni| (oi, ni)))
        .collect();
    let lis_old_indices = lis_pairs(&matched_pairs);

    let mut changes = Vec::new();
    for &(oi, ni) in &matched_pairs {
        if !lis_old_indices.contains(&oi) {
            changes.push(HeadingChange::Moved {
                level: new[ni].level,
                title: new[ni].title.clone(),
                from_index: oi,
                to_index: ni,
            });
        }
    }

    // 3. Match unmatched headings with the same `#(id)` as renames.
    let mut old_unmatched = vec![false; old.len()];
    for (oi, m) in old_matched.iter().enumerate() {
        if m.is_none() {
            old_unmatched[oi] = true;
        }
    }
    let mut new_unmatched: Vec<bool> = new_used.iter().map(|used| !used).collect();

    for oi in 0..old.len() {
        if !old_unmatched[oi] {
            continue;
        }
        let Some(old_id) = &old[oi].id else {
            continue;
        };
        if let Some(ni) = (0..new.len())
            .find(|&ni| new_unmatched[ni] && new[ni].id.as_deref() == Some(old_id.as_str()))
        {
            old_unmatched[oi] = false;
            new_unmatched[ni] = false;
            changes.push(HeadingChange::Renamed {
                from_level: old[oi].level,
                to_level: new[ni].level,
                from_title: old[oi].title.clone(),
                to_title: new[ni].title.clone(),
            });
        }
    }

    // 4. Pair positional 1-to-1 / same-level renames within gaps between LIS anchors.
    let mut anchors: Vec<(usize, usize)> = matched_pairs
        .iter()
        .copied()
        .filter(|(oi, _)| lis_old_indices.contains(oi))
        .collect();
    anchors.push((old.len(), new.len()));

    let mut prev_old = 0usize;
    let mut prev_new = 0usize;
    for (anchor_old, anchor_new) in anchors {
        let gap_old: Vec<usize> = (prev_old..anchor_old)
            .filter(|&oi| old_unmatched[oi])
            .collect();
        let gap_new: Vec<usize> = (prev_new..anchor_new)
            .filter(|&ni| new_unmatched[ni])
            .collect();

        pair_gap_renames(
            old,
            new,
            &gap_old,
            &gap_new,
            &mut old_unmatched,
            &mut new_unmatched,
            &mut changes,
        );

        prev_old = anchor_old.saturating_add(1);
        prev_new = anchor_new.saturating_add(1);
    }

    // 5. Remaining unmatched headings are removals or additions.
    for (oi, oh) in old.iter().enumerate() {
        if old_unmatched[oi] {
            changes.push(HeadingChange::Removed {
                level: oh.level,
                title: oh.title.clone(),
            });
        }
    }
    for (ni, nh) in new.iter().enumerate() {
        if new_unmatched[ni] {
            changes.push(HeadingChange::Added {
                level: nh.level,
                title: nh.title.clone(),
            });
        }
    }

    changes
}

fn pair_gap_renames(
    old: &[HeadingInfo],
    new: &[HeadingInfo],
    gap_old: &[usize],
    gap_new: &[usize],
    old_unmatched: &mut [bool],
    new_unmatched: &mut [bool],
    changes: &mut Vec<HeadingChange>,
) {
    if gap_old.len() == 1 && gap_new.len() == 1 {
        let oi = gap_old[0];
        let ni = gap_new[0];
        old_unmatched[oi] = false;
        new_unmatched[ni] = false;
        changes.push(HeadingChange::Renamed {
            from_level: old[oi].level,
            to_level: new[ni].level,
            from_title: old[oi].title.clone(),
            to_title: new[ni].title.clone(),
        });
        return;
    }

    // For larger gaps, pair unique same-level renames or exact same-title level changes.
    for &oi in gap_old {
        if !old_unmatched[oi] {
            continue;
        }
        let matching_title: Vec<usize> = gap_new
            .iter()
            .copied()
            .filter(|&ni| new_unmatched[ni] && new[ni].title == old[oi].title)
            .collect();
        if matching_title.len() == 1 {
            let ni = matching_title[0];
            old_unmatched[oi] = false;
            new_unmatched[ni] = false;
            changes.push(HeadingChange::Renamed {
                from_level: old[oi].level,
                to_level: new[ni].level,
                from_title: old[oi].title.clone(),
                to_title: new[ni].title.clone(),
            });
            continue;
        }

        let same_level_old_count = gap_old
            .iter()
            .filter(|&&k| old_unmatched[k] && old[k].level == old[oi].level)
            .count();
        let same_level_new: Vec<usize> = gap_new
            .iter()
            .copied()
            .filter(|&ni| new_unmatched[ni] && new[ni].level == old[oi].level)
            .collect();
        if same_level_old_count == 1 && same_level_new.len() == 1 {
            let ni = same_level_new[0];
            old_unmatched[oi] = false;
            new_unmatched[ni] = false;
            changes.push(HeadingChange::Renamed {
                from_level: old[oi].level,
                to_level: new[ni].level,
                from_title: old[oi].title.clone(),
                to_title: new[ni].title.clone(),
            });
        }
    }
}

fn lis_pairs(pairs: &[(usize, usize)]) -> BTreeSet<usize> {
    if pairs.is_empty() {
        return BTreeSet::new();
    }

    let n = pairs.len();
    let mut dp = vec![1usize; n];
    let mut prev = vec![None; n];

    for i in 0..n {
        for j in 0..i {
            if pairs[j].1 < pairs[i].1 && dp[j] + 1 > dp[i] {
                dp[i] = dp[j] + 1;
                prev[i] = Some(j);
            }
        }
    }

    let mut best_idx = 0;
    for i in 1..n {
        if dp[i] >= dp[best_idx] {
            best_idx = i;
        }
    }

    let mut result = BTreeSet::new();
    let mut cur = Some(best_idx);
    while let Some(idx) = cur {
        result.insert(pairs[idx].0);
        cur = prev[idx];
    }
    result
}

fn diff_links(old: &[LinkInfo], new: &[LinkInfo]) -> Vec<LinkChange> {
    let mut new_counts: BTreeMap<&LinkInfo, usize> = BTreeMap::new();
    for link in new {
        *new_counts.entry(link).or_insert(0) += 1;
    }

    let mut old_counts: BTreeMap<&LinkInfo, usize> = BTreeMap::new();
    for link in old {
        *old_counts.entry(link).or_insert(0) += 1;
    }

    let mut changes = Vec::new();
    let mut remaining_new = new_counts.clone();
    for link in old {
        if let Some(count) = remaining_new.get_mut(link)
            && *count > 0
        {
            *count -= 1;
        } else {
            changes.push(LinkChange::Removed(link.clone()));
        }
    }

    let mut remaining_old = old_counts;
    for link in new {
        if let Some(count) = remaining_old.get_mut(link)
            && *count > 0
        {
            *count -= 1;
        } else {
            changes.push(LinkChange::Added(link.clone()));
        }
    }

    changes
}

fn inlines_to_plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for (idx, inline) in inlines.iter().enumerate() {
        match inline {
            Inline::Text(t) => out.push_str(&t.value),
            Inline::Raw(t) => out.push_str(&t.value),
            Inline::SoftBreak(_) => {
                let before = out.chars().last();
                let after = inlines.get(idx + 1).and_then(Inline::first_char);
                out.push_str(softbreak_join(before, after));
            }
            Inline::LineBreak(_) => out.push(' '),
            Inline::Element(el) => {
                if let Some(content) = &el.content {
                    out.push_str(&blocks_to_plain(content));
                } else if let Some((_, target)) =
                    link_target_of(el.as_view()).or_else(|| path_target_of(el.as_view()))
                {
                    out.push_str(&target);
                }
            }
            Inline::Expr(_) | Inline::Hole(_) | Inline::TypeSlot(_) => {}
        }
    }
    out
}

fn blocks_to_plain(blocks: &[Block]) -> String {
    let mut out = String::new();
    for (idx, block) in blocks.iter().enumerate() {
        if idx > 0 && !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
        match block {
            Block::Paragraph(p) => out.push_str(&inlines_to_plain(&p.content)),
            Block::Element(el) => {
                if let Some(content) = &el.content {
                    out.push_str(&blocks_to_plain(content));
                }
            }
            Block::Section(sec) => {
                out.push_str(&inlines_to_plain(&sec.title));
                let body = blocks_to_plain(&sec.blocks);
                if !body.is_empty() {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(&body);
                }
            }
            Block::List(list) => {
                for item in &list.items {
                    let text = blocks_to_plain(&item.content);
                    if !text.is_empty() {
                        if !out.is_empty() {
                            out.push(' ');
                        }
                        out.push_str(&text);
                    }
                }
            }
            Block::Expr(_) | Block::Hole(_) | Block::TypeSlot(_) => {}
        }
    }
    out
}

fn format_value(value: &Value) -> String {
    if let Ok(plain) = value.to_plain() {
        return format_plain_value(&plain);
    }
    match value {
        Value::Tuple(tuple) => format!("({})", format_tuple_contents(tuple)),
        Value::Constructor(callee, args) => format!("{callee}({})", format_tuple_contents(args)),
        Value::Element(el) => format_element_view(el.as_view()),
        Value::Blocks(blocks) => format!("[{}]", blocks_to_plain(blocks).trim()),
        Value::Expr(_) => "$(...)".to_owned(),
        Value::Hole(_) => "<?>".to_owned(),
        Value::TypeSlot(_) => "<$type>".to_owned(),
        Value::Scalar(_) => "auto".to_owned(),
    }
}

fn format_element_view(view: ElementView<'_>) -> String {
    match &view.data.args {
        Some(args) => format!("@{}({})", view.name, format_tuple_contents(args)),
        None => format!("@{}", view.name),
    }
}

fn format_tuple_contents(tuple: &Tuple) -> String {
    tuple
        .into_iter()
        .map(|entry| {
            let val = format_value(entry.value());
            match entry.key() {
                Some(EntryKey::Name(name)) => format!("{name}: {val}"),
                Some(EntryKey::TypeSlot(_)) => format!("<$type>: {val}"),
                None => val,
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_plain_value(plain: &PlainValue) -> String {
    match plain {
        PlainValue::Null => "none".to_owned(),
        PlainValue::Bool(b) => b.to_string(),
        PlainValue::Int(i) => i.to_string(),
        PlainValue::Float(f) => f.to_string(),
        PlainValue::Text(s) => s.clone(),
        PlainValue::Array(items) => {
            let inner = items
                .iter()
                .map(format_plain_value)
                .collect::<Vec<_>>()
                .join(", ");
            format!("({inner})")
        }
        PlainValue::Object(entries) => {
            let inner = entries
                .iter()
                .map(|(k, v)| format!("{k}: {}", format_plain_value(v)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("({inner})")
        }
    }
}

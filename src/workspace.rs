//! The open document and the work of loading it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use blockdata::BlockTable;
use gpui::{AppContext, AsyncApp, Context, SharedString, Task, WeakEntity};
use schematic::{Region, Schematic};

use crate::status::{Severity, Status};

/// A schematic open in the window.
pub struct Document {
    pub path: Option<PathBuf>,
    pub schematic: Schematic,
    /// Block facts for the Minecraft version the schematic was saved in.
    pub table: &'static BlockTable,
    pub active_region: usize,
    pub history: edit::History,
}

/// One row of the material list: an item and how many are needed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Material {
    pub item: SharedString,
    pub count: u64,
}

/// One row of the palette: a block (ignoring properties) and how many are placed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    pub block: SharedString,
    pub count: u64,
}

impl Document {
    pub fn title(&self) -> SharedString {
        let name = self.schematic.metadata.name.trim();
        if !name.is_empty() {
            return SharedString::from(name.to_owned());
        }
        self.path
            .as_deref()
            .and_then(Path::file_stem)
            .and_then(|stem| stem.to_str())
            .map_or_else(
                || "Untitled".into(),
                |stem| SharedString::from(stem.to_owned()),
            )
    }

    pub fn active_region(&self) -> Option<&Region> {
        self.schematic.regions().get(self.active_region)
    }

    /// Items needed to build every region, most-needed first.
    pub fn materials(&self) -> Vec<Material> {
        materials(self.schematic.regions(), self.table)
    }

    /// Placed blocks by name across every region, most common first.
    pub fn palette(&self) -> Vec<PaletteEntry> {
        palette(self.schematic.regions())
    }
}

fn materials(regions: &[Region], table: &BlockTable) -> Vec<Material> {
    let mut totals: Vec<Material> = Vec::new();
    for region in regions {
        let states = region.palette().states();
        for (state, count) in states.iter().zip(region.block_counts()) {
            if count == 0 {
                continue;
            }
            for (item, per_block) in table.materials(state.name(), state.properties()) {
                let needed = count.saturating_mul(u64::from(per_block));
                add(
                    &mut totals,
                    item,
                    needed,
                    |row| &mut row.count,
                    |item, count| Material { item, count },
                );
            }
        }
    }
    totals.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.item.cmp(&b.item)));
    totals
}

fn palette(regions: &[Region]) -> Vec<PaletteEntry> {
    let mut totals: Vec<PaletteEntry> = Vec::new();
    for region in regions {
        let states = region.palette().states();
        for (state, count) in states.iter().zip(region.block_counts()) {
            if count == 0 || state.is_air() {
                continue;
            }
            add(
                &mut totals,
                state.name(),
                count,
                |row| &mut row.count,
                |block, count| PaletteEntry { block, count },
            );
        }
    }
    totals.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.block.cmp(&b.block)));
    totals
}

/// Adds `count` to the row named `name`, creating it if needed.
fn add<Row>(
    rows: &mut Vec<Row>,
    name: &str,
    count: u64,
    count_of: impl Fn(&mut Row) -> &mut u64,
    make: impl FnOnce(SharedString, u64) -> Row,
) where
    Row: HasName,
{
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    if let Some(row) = rows.iter_mut().find(|row| row.name() == short) {
        let total = count_of(row);
        *total = total.saturating_add(count);
    } else {
        rows.push(make(SharedString::from(short.to_owned()), count));
    }
}

trait HasName {
    fn name(&self) -> &str;
}

impl HasName for Material {
    fn name(&self) -> &str {
        &self.item
    }
}

impl HasName for PaletteEntry {
    fn name(&self) -> &str {
        &self.block
    }
}

/// Splits a count into Minecraft stacks of 64, e.g. `3 × 64 + 12`.
pub fn stacks(count: u64) -> String {
    let (full, rest) = (count / 64, count % 64);
    match (full, rest) {
        (0, rest) => rest.to_string(),
        (full, 0) => format!("{full} × 64"),
        (full, rest) => format!("{full} × 64 + {rest}"),
    }
}

/// The material list as plain text: one line per item, with stack counts.
pub fn materials_text(title: &str, rows: &[Material]) -> String {
    let width = rows.iter().map(|row| row.item.len()).max().unwrap_or(0);
    let mut text = format!("Materials for {title}\n\n");
    for row in rows {
        // Writing to a String cannot fail.
        let _ = writeln!(
            text,
            "{:<width$}  {:>8}  {}",
            row.item,
            row.count,
            stacks(row.count)
        );
    }
    text
}

/// The material list as CSV, quoting names so spreadsheets read them safely.
pub fn materials_csv(rows: &[Material]) -> String {
    let mut csv = "item,count,stacks,remainder\n".to_owned();
    for row in rows {
        let name = row.item.replace('"', "\"\"");
        let _ = writeln!(
            csv,
            "\"{name}\",{},{},{}",
            row.count,
            row.count / 64,
            row.count % 64
        );
    }
    csv
}

/// Holds the open document, if any. Views observe it and redraw when it changes.
#[derive(Default)]
pub struct Workspace {
    pub document: Option<Document>,
    /// Bumped whenever a different document is opened.
    pub revision: u64,
    loading: Option<Task<()>>,
    saving: Option<Task<()>>,
}

impl Workspace {
    pub const fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// Reads and decodes `path` off the UI thread, then replaces the open document.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        Status::post(Severity::Info, format!("Opening {name}…"), cx);
        let read_path = path.clone();
        let read = cx.background_spawn(async move {
            let bytes = std::fs::read(&read_path).map_err(|error| error.to_string())?;
            schematic::read_any(&bytes).map_err(|error| error.to_string())
        });
        self.loading = Some(cx.spawn(
            async move |workspace: WeakEntity<Self>, cx: &mut AsyncApp| {
                let result = read.await;
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.loading = None;
                    match result {
                        Ok(schematic) => {
                            let table = BlockTable::for_data_version(
                                schematic
                                    .data_version
                                    .unwrap_or(schematic::DEFAULT_DATA_VERSION),
                            );
                            let regions = schematic.regions().len();
                            Status::post(
                                Severity::Success,
                                format!(
                                    "Opened {name}: {regions} region{}, Minecraft {}",
                                    if regions == 1 { "" } else { "s" },
                                    table.minecraft_version()
                                ),
                                cx,
                            );
                            workspace.revision = workspace.revision.wrapping_add(1);
                            workspace.document = Some(Document {
                                path: Some(path),
                                schematic,
                                table,
                                active_region: 0,
                                history: edit::History::default(),
                            });
                        }
                        Err(error) => {
                            Status::post(
                                Severity::Error,
                                format!("Could not open {name}: {error}"),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
            },
        ));
        cx.notify();
    }

    /// Whether there are changes since the document was opened or last saved.
    pub fn is_dirty(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.history.is_dirty())
    }

    /// Writes the document to `path`, in the format its extension names. Encoding and writing
    /// happen off the UI thread; the file is replaced atomically.
    pub fn save_to(&mut self, path: PathBuf, cx: &Context<Self>) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let encoded = encode(&document.schematic, &path);
        let target = path.clone();
        let write = cx.background_spawn(async move {
            let bytes = encoded?;
            write_atomically(&target, &bytes)
        });
        self.saving = Some(cx.spawn(
            async move |workspace: WeakEntity<Self>, cx: &mut AsyncApp| {
                let result = write.await;
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.saving = None;
                    let name = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    match result {
                        Ok(()) => {
                            if let Some(document) = workspace.document.as_mut() {
                                document.history.mark_saved();
                                document
                                    .schematic
                                    .recompute_metadata(schematic::now_millis());
                                document.path = Some(path);
                            }
                            Status::post(Severity::Success, format!("Saved {name}"), cx);
                        }
                        Err(error) => {
                            Status::post(
                                Severity::Error,
                                format!("Could not save {name}: {error}"),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
            },
        ));
    }

    /// The path plain Save may overwrite: only a `.litematic` file, so other formats are never
    /// converted without the user choosing to.
    pub fn save_path(&self) -> Option<PathBuf> {
        let path = self.document.as_ref()?.path.as_ref()?;
        is_litematic(path).then(|| path.clone())
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.step(true, cx);
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.step(false, cx);
    }

    fn step(&mut self, undo: bool, cx: &mut Context<Self>) {
        let Some(document) = self.document.as_mut() else {
            return;
        };
        let result = if undo {
            document.history.undo(&mut document.schematic)
        } else {
            document.history.redo(&mut document.schematic)
        };
        match result {
            Ok(Some(_touched)) => cx.notify(),
            Ok(None) => {}
            Err(error) => Status::post(Severity::Error, format!("Could not undo: {error}"), cx),
        }
    }

    pub fn select_region(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(document) = self.document.as_mut()
            && index < document.schematic.regions().len()
        {
            document.active_region = index;
            cx.notify();
        }
    }
}

fn is_litematic(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("litematic"))
}

/// Encodes for the format named by the extension: `.litematic`, `.schem` (Sponge v3) or `.nbt`
/// (vanilla structure). Several regions are flattened for the single-region formats.
fn encode(schematic: &Schematic, path: &Path) -> Result<Vec<u8>, String> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    let options = schematic::ExportOptions::default();
    let result = match extension.as_deref() {
        Some("litematic") => schematic::litematic::write(schematic),
        Some("schem") => {
            schematic::sponge::write(schematic, schematic::sponge::SpongeVersion::V3, &options)
        }
        Some("nbt") => schematic::structure::write(schematic, &options),
        _ => return Err("use a .litematic, .schem or .nbt file name".to_owned()),
    };
    result.map_err(|error| error.to_string())
}

/// Writes beside the target and renames over it, so a failed save never leaves a half-written
/// schematic in place of the user's file.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".saving");
    let temporary = PathBuf::from(temporary);
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        error.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use schematic::BlockState;

    fn region() -> Region {
        let mut region = Region::new("test", [0, 0, 0], [4, 1, 1]).unwrap();
        let slab = BlockState::new(
            "minecraft:oak_slab",
            vec![("type".to_owned(), "double".to_owned())],
        );
        region.set_block([0, 0, 0], &slab).unwrap();
        region
            .set_block([1, 0, 0], &BlockState::simple("minecraft:stone"))
            .unwrap();
        region
            .set_block([2, 0, 0], &BlockState::simple("minecraft:stone"))
            .unwrap();
        region
    }

    #[test]
    fn materials_apply_block_specific_counts_and_sort_by_need() {
        let table = BlockTable::latest();
        let rows = materials(&[region(), region()], table);
        assert_eq!(
            rows,
            vec![
                Material {
                    item: "oak_slab".into(),
                    count: 4
                },
                Material {
                    item: "stone".into(),
                    count: 4
                },
            ]
        );
    }

    #[test]
    fn palette_merges_states_by_block_name_and_skips_air() {
        let rows = palette(&[region()]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.first().map(|row| row.block.as_ref()), Some("stone"));
    }

    #[test]
    fn save_writes_atomically_and_reads_back() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-save");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("round-trip.litematic");
        let mut schematic = Schematic::new("round trip");
        schematic.add_region(region()).unwrap();
        write_atomically(&path, &encode(&schematic, &path).unwrap()).unwrap();
        let back = schematic::read_any(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(palette(back.regions()), palette(schematic.regions()));
        assert!(!dir.join("round-trip.litematic.saving").exists());
        assert!(encode(&schematic, &dir.join("notes.txt")).is_err());
    }

    #[test]
    fn csv_has_one_quoted_row_per_item() {
        let rows = vec![Material {
            item: "oak_slab".into(),
            count: 130,
        }];
        assert_eq!(
            materials_csv(&rows),
            "item,count,stacks,remainder\n\"oak_slab\",130,2,2\n"
        );
    }

    #[test]
    fn stacks_reads_like_a_builder_would_say_it() {
        assert_eq!(stacks(12), "12");
        assert_eq!(stacks(128), "2 × 64");
        assert_eq!(stacks(204), "3 × 64 + 12");
    }
}

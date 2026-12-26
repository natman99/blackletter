//! Blackletter: D&D 5e character sheets + dungeon tracking, one GPUI app.

mod asi_view;
mod autosave;
mod campaign;
mod class_view;
mod design;
mod dungeon_view;
mod field;
mod files;
mod form;
mod levelup_view;
mod monster_workshop;
mod picker;
mod planner_view;
mod root;
mod session;
mod sheet_view;
mod theme;
mod wiki_view;
mod wizard;

use gpui::{
    App, AppContext as _, Bounds, SharedString, TitlebarOptions, WindowBounds, WindowOptions, px,
};
use root::RootView;
use std::borrow::Cow;
use std::path::PathBuf;

/// Path-based `AssetSource` (design-language.md §2): serves the in-app
/// nib mark from `assets/`. Resolution order: `BLACKLETTER_ASSETS` env,
/// then `assets/` next to the executable's worktree root (target/debug
/// lives two levels under it), then CWD.
struct PathAssets(PathBuf);

impl gpui::AssetSource for PathAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let full = self.0.join(path);
        match std::fs::read(&full) {
            Ok(bytes) => Ok(Some(Cow::Owned(bytes))),
            Err(_) => Ok(None),
        }
    }
    fn list(&self, _path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

fn assets_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("BLACKLETTER_ASSETS") {
        return PathBuf::from(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        // exe: <root>/target/{debug,release}/blackletter -> <root>/assets
        for up in [3, 2, 1] {
            let mut p = exe.clone();
            for _ in 0..up {
                p = p.parent().map(PathBuf::from).unwrap_or_default();
            }
            p.push("assets");
            if p.is_dir() {
                return p;
            }
        }
    }
    PathBuf::from("assets")
}

fn main() {
    // `blackletter <sheet.json>` opens a sheet at an arbitrary path —
    // including one outside any campaign's characters/ folder, which the
    // ctrl-p picker cannot reach.
    let open_arg: Option<std::path::PathBuf> =
        std::env::args().nth(1).map(std::path::PathBuf::from);
    let session_path = session::session_path();
    let session = session_path
        .as_ref()
        .map(|p| session::load(p))
        .unwrap_or_default();
    let (w, h) = session.window_size.unwrap_or((1100., 760.));

    let app = gpui_platform::application().with_assets(PathAssets(assets_dir()));
    app.run(move |cx: &mut App| {
        // The app's face travels with the binary (OFL — license bundled
        // at assets/fonts/Allo-OFL.txt): register the embedded Allo
        // variable font into the text system so design::SANS resolves
        // even on machines where the font isn't installed. A
        // system-installed copy just duplicates the face — harmless.
        const ALLO: &[u8] = include_bytes!("../assets/fonts/AlloVariable-400to900-Round62.ttf");
        if let Err(e) = cx
            .text_system()
            .add_fonts(vec![std::borrow::Cow::Borrowed(ALLO)])
        {
            eprintln!("bundled Allo font not loaded: {e:#}");
        }
        cx.bind_keys(root::keybindings());
        cx.bind_keys(dungeon_view::keybindings());
        cx.bind_keys(sheet_view::keybindings());
        cx.bind_keys(field::field_keys(dungeon_view::FIELD_CTX));
        cx.bind_keys(picker::picker_keys());
        cx.bind_keys(form::form_keys());
        cx.bind_keys(wizard::wizard_keys());
        cx.bind_keys(levelup_view::levelup_keys());
        cx.bind_keys(planner_view::planner_keys());
        cx.bind_keys(monster_workshop::monster_workshop_keys());
        cx.bind_keys(class_view::class_keys());
        cx.bind_keys(asi_view::asi_keys());
        cx.bind_keys(wiki_view::wiki_keys());
        autosave::Autosave::init(cx);
        // The SRD corpus loads once at startup (vendored `srd/`, see Task
        // 4.1); a missing corpus only disables the pickers, never the app.
        let corpus = blackletter_types::database::corpus::Corpus::load_vendored()
            .ok()
            .map(|mut corpus| {
                // User content pack (non-SRD owned content, runtime-only):
                // upserted into the SRD tables so subclass pickers and
                // level grants see it. A campaign-level pack layers on
                // top of this one (RootView::refresh_campaign_corpus).
                // A malformed pack is reported but never blocks startup.
                if let Some(dir) = session::user_corpus_dir()
                    && let Err(e) = corpus.merge_dir(&dir)
                {
                    eprintln!("user corpus pack not loaded: {e:#}");
                }
                std::sync::Arc::new(corpus)
            });
        // The custom-content library (Task 4.3) is the second content
        // source: cached on disk, merged into every picker.
        let library = session::library_path()
            .and_then(|p| blackletter_types::library::Library::load(&p).ok())
            .unwrap_or_default();
        // Resolve the theme before the first frame so the window never
        // paints in the wrong palette (system-follow reads the portal).
        theme::set_theme(session.theme, cx.window_appearance());
        let window = match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    gpui::size(px(w), px(h)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Blackletter".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| {
                let root = cx.new(|cx| {
                    RootView::new(
                        cx,
                        session,
                        session_path,
                        corpus,
                        library,
                        session::library_path(),
                        session::overrides_path(),
                    )
                });
                // Warm the wiki index at startup, not on the first
                // ctrl-3: the debug build costs ~30ms and that used to
                // land as a hitch when the tab opened.
                root.update(cx, |view, cx| {
                    let _ = view.build_wiki(cx);
                    // Follow external library.json writes (MCP agent
                    // scrapes) while the app is open.
                    view.start_library_watch(cx);
                });
                root
            },
        ) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("blackletter: {e}");
                std::process::exit(1);
            }
        };
        // The root takes the keyboard the moment it exists, so the global
        // ctrl-1/ctrl-2 chords work before any click. A restored dungeon
        // mode also builds (and focuses) its view here.
        let _ = window.update(cx, |view, window, cx| {
            view.init_theme(window);
            match view.mode() {
                root::Mode::Dungeon => view.ensure_dungeon(window, cx),
                root::Mode::Wiki => view.ensure_wiki(window, cx),
                root::Mode::Sheet => view.ensure_sheet(window, cx),
                root::Mode::Workshop => {
                    // A restored workshop session gets its sheet AND
                    // its Planner immediately (the Planner loads from
                    // the sheet; the placeholder would otherwise lie
                    // at startup), with the keyboard left on the
                    // Planner.
                    view.ensure_sheet(window, cx);
                    view.ensure_planner(window, cx);
                }
            }
            if let Some(path) = &open_arg {
                view.open_sheet_path(path, window, cx);
            }
        });
    });
}

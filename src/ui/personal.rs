//! Local library and queue, using the active Spotifast palette.
use crate::{
    app::App,
    i18n::Locale,
    model::Action,
    personal::{Request, Song},
    theme::{self, Icon},
};
use egui::{Align2, Rect, RichText, Sense, Ui, pos2, vec2};

pub fn title(locale: Locale) -> &'static str {
    if locale == Locale::French {
        "Titres locaux"
    } else {
        "Local tracks"
    }
}
fn duration(ms: u32) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}
fn metadata(ui: &Ui, app: &App, s: &Song, rect: Rect, active: bool) {
    let p = app.palette;
    let cover = Rect::from_center_size(pos2(rect.left() + 20., rect.center().y), vec2(38., 38.));
    super::widgets::paint_cover(
        ui,
        &p,
        Some(&crate::local_tags::art_url(&s.path)),
        cover,
        5.,
        Icon::Music,
        Some(app.backend.art()),
    );
    let paint = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let name = pos2(rect.left() + 49., rect.center().y);
    paint.text(
        name - vec2(0., 9.),
        Align2::LEFT_CENTER,
        &s.title,
        theme::bold(14.),
        if active { p.accent } else { p.text },
    );
    let details = if s.artist.is_empty() && s.album.is_empty() {
        s.path
            .parent()
            .and_then(|d| d.file_name())
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        [s.artist.as_str(), s.album.as_str()]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    paint.text(
        name + vec2(0., 10.),
        Align2::LEFT_CENTER,
        details,
        theme::regular(12.),
        p.secondary,
    );
}
pub fn show(app: &mut App, ui: &mut Ui) {
    let p = app.palette;
    let fr = app.locale == Locale::French;
    let tr = |a: &'static str, b: &'static str| if fr { a } else { b };
    ui.add_space(16.);
    ui.label(
        RichText::new(title(app.locale))
            .font(theme::bold(29.))
            .color(p.text),
    );
    ui.add_space(6.);
    ui.horizontal_wrapped(|ui| {
        if theme::pill_button(ui, &p, tr("Ajouter un dossier", "Add folder"), true).clicked() {
            app.actions.push(Action::Personal(Request::Pick));
        }
        if theme::icon_button(
            ui,
            Icon::Refresh,
            18.,
            p.secondary,
            p.text,
            tr("Actualiser", "Refresh"),
        )
        .clicked()
        {
            app.actions.push(Action::Personal(Request::Refresh));
        }
        if app.personal.scanning() {
            ui.spinner();
        }
        ui.colored_label(
            p.secondary,
            app.locale.song_count(app.personal.shown.len() as u32),
        );
    });
    if app.settings.personal_folders.is_empty() {
        ui.add_space(15.);
        ui.colored_label(p.secondary,tr("Choisis un dossier de musique sur ce PC. Ses sous-dossiers seront inclus. Les fichiers restent sur ton ordinateur.","Choose a music folder on this computer. Subfolders are included. Files stay on this computer."));
        ui.add_space(5.);
        ui.colored_label(p.dim, "MP3  ·  FLAC  ·  WAV  ·  Ogg Vorbis  ·  M4A / AAC");
        return;
    }
    for (i, path) in app.settings.personal_folders.iter().enumerate() {
        ui.horizontal(|ui| {
            if theme::icon_button(
                ui,
                Icon::X,
                14.,
                p.secondary,
                p.text,
                tr(
                    "Retirer de la bibliothèque sans supprimer les fichiers",
                    "Remove from library without deleting files",
                ),
            )
            .clicked()
            {
                app.actions.push(Action::Personal(Request::Remove(i)));
            }
            ui.add(egui::Label::new(RichText::new(path).color(p.secondary)).truncate())
                .on_hover_text(path);
        });
    }
    if app.personal.errors > 0 {
        ui.colored_label(
            p.warning,
            tr(
                "Certains dossiers sont inaccessibles.",
                "Some folders are unavailable.",
            ),
        );
    }
    if let Some(e) = &app.personal.error {
        ui.colored_label(p.danger, e);
    }
    ui.add_space(8.);
    ui.horizontal_wrapped(|ui| {
        if app.personal.current.is_some()
            && theme::icon_button(
                ui,
                Icon::X,
                18.,
                p.secondary,
                p.text,
                tr("Revenir à Spotify", "Return to Spotify"),
            )
            .clicked()
        {
            app.actions.push(Action::Personal(Request::Stop));
        }
        if !app.personal.shown.is_empty()
            && theme::pill_button(ui, &p, tr("Lire", "Play"), true).clicked()
        {
            app.actions.push(Action::Personal(Request::Start(0)));
        }
        if ui
            .add(
                egui::TextEdit::singleline(&mut app.personal.query)
                    .desired_width(240.)
                    .hint_text(tr("Titre, artiste ou album", "Title, artist or album")),
            )
            .changed()
        {
            app.personal.filter();
        }
    });
    ui.add_space(9.);
    if app.personal.shown.is_empty() && !app.personal.scanning() {
        ui.colored_label(
            p.secondary,
            tr("Aucun titre trouvé.", "No matching tracks."),
        );
    }
    // Allocate the full scroll extent but lay out only the visible rows.
    let height = 54.;
    let (area, _) = ui.allocate_exact_size(
        vec2(
            ui.available_width(),
            height * app.personal.shown.len() as f32,
        ),
        Sense::hover(),
    );
    let start = ((ui.clip_rect().top() - area.top()) / height).floor() as usize;
    let end = ((ui.clip_rect().bottom() - area.top()) / height).ceil() as usize;
    for i in start..end.min(app.personal.shown.len()) {
        let song = &app.personal.shown[i];
        let active = app
            .personal
            .current
            .as_ref()
            .is_some_and(|s| s.path == song.path);
        let row = Rect::from_min_size(
            area.min + vec2(0., height * i as f32),
            vec2(area.width(), height),
        );
        let res = ui.interact(row, ui.scope_id().with(("local", i)), Sense::click());
        if res.hovered() || active {
            ui.painter().rect_filled(
                row,
                6.,
                if res.hovered() {
                    p.surface_hover
                } else {
                    p.surface_active
                },
            );
        }
        let icon = if active && !app.personal.paused {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        theme::paint_icon(
            ui,
            icon,
            Rect::from_center_size(pos2(row.left() + 18., row.center().y), vec2(15., 15.)),
            15.,
            if active { p.accent } else { p.secondary },
        );
        let mut info = row;
        info.min.x += 37.;
        info.max.x -= 68.;
        if app.settings.personal_favorites.contains(&song.media_id()) {
            info.max.x -= 24.;
            theme::paint_icon(
                ui,
                Icon::HeartFilled,
                Rect::from_center_size(row.right_center() - vec2(76., 0.), vec2(15., 15.)),
                15.,
                p.accent,
            );
        }
        metadata(ui, app, song, info, active);
        if song.ms > 0 {
            ui.painter().text(
                row.right_center() - vec2(10., 0.),
                Align2::RIGHT_CENTER,
                duration(song.ms),
                theme::regular(13.),
                p.secondary,
            );
        }
        if res.clicked() {
            app.actions.push(Action::Personal(if active {
                Request::Toggle
            } else {
                Request::Start(i)
            }));
        }
        res.on_hover_text(song.path.display().to_string());
    }
}

pub fn queue(app: &mut App, ui: &mut Ui) {
    ui.label(RichText::new(title(app.locale)).strong());
    for (i, song) in app.personal.queue.iter().enumerate() {
        let active = app
            .personal
            .current
            .as_ref()
            .is_some_and(|s| s.path == song.path);
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::click());
        if ui.is_rect_visible(rect) {
            metadata(ui, app, song, rect, active);
        }
        if response.clicked() {
            app.actions.push(Action::Personal(if active {
                Request::Toggle
            } else {
                Request::Jump(i)
            }));
        }
    }
}

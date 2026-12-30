//! The settings, and the announcement of a new version.

use iced::widget::{button, column, container, mouse_area, row, space, text, text_input, toggler, scrollable};
use iced::{Center, Element, Fill, mouse};

use super::icon::Icon;
use super::{strong, theme, tool};
use crate::app::{App, Message};
use crate::store::PLACES_LIMIT;
use crate::ui::theme::{Accent, Appearance, Palette};
use crate::update::{Available, Version};

const WIDTH: f32 = 360.0;

/// The settings, floating over the top right of the page view.
pub fn panel(app: &App) -> Element<'_, Message> {
    let palette = app.palette;
    let settings = &app.settings;
    let updates = &app.updates;

    let header = row![
        text("Settings").size(theme::TEXT).font(strong()),
        space().width(Fill),
        tool(
            palette,
            Icon::Close,
            "Close  Esc",
            Some(Message::Escape),
            false
        ),
    ]
    .align_y(Center);

    let places = column![
        switch(
            palette,
            "Reopen documents where I left off",
            settings.remember_places,
            Message::RememberPlaces,
        ),
        row![
            note(
                palette,
                format!(
                    "The paths of the last {PLACES_LIMIT}, and your place in each, \
                     are kept on this computer only."
                )
            ),
            quiet(palette, "Clear", Some(Message::ForgetPlaces)),
        ]
        .spacing(12)
        .align_y(Center),
    ]
    .spacing(8);

    let savings = column![
        text("Performance").size(theme::TEXT).font(strong()),
        switch(palette, "Save memory", settings.save_memory, Message::SaveMemory),
        note(
            palette,
            "Keeps only the pages near you. Others take a moment to sharpen \
             when you scroll or zoom."
                .to_owned()
        ),
        switch(palette, "Save power", settings.save_power, Message::SavePower),
        note(
            palette,
            "HyperGlass follows the desktop at 30 frames a second, and pauses \
             while another window is in front."
                .to_owned()
        ),
    ]
    .spacing(8);

    let (status, action) = match &updates.available {
        _ if updates.checking => ("Checking for updates…".to_owned(), None),
        Some(available) => (announce(available), Some(install(app, available))),
        None => (
            updates
                .status
                .clone()
                .unwrap_or_else(|| format!("Folio {}", Version::current())),
            Some(quiet(palette, "Check now", Some(Message::CheckNow))),
        ),
    };

    let _updates = column![
        switch(
            palette,
            "Check for updates once a day",
            settings.check_for_updates,
            Message::CheckForUpdates,
        ),
        row![note(palette, status)]
            .push(action)
            .spacing(12)
            .align_y(Center),
    ]
    .spacing(8);

    let mut themes = row!().spacing(6).align_y(Center);
    for appearance in Appearance::ALL {
        let selected = appearance == palette.appearance;
        themes = themes.push(button(text(appearance.label()).size(12)).padding([7,10])
            .on_press(Message::SelectTheme(appearance))
            .style(move |_,state| if selected {theme::primary_button(palette,state)}
                else {theme::quiet_button(palette,state)}));
    }
    let glass_hint=(palette.appearance==Appearance::Glass).then(|| {
        let status=if palette.native_glass {"HyperGlass (GPU) - live desktop"} else {"Styled glass (HyperGlass unavailable)"};
        text(status).size(theme::TEXT_SMALL).color(palette.muted)
    });
    let appearance = column![text("Appearance").size(theme::TEXT).font(strong()), themes].push(glass_hint).spacing(7);
    let mode_button=|label,choice|{
        let selected=settings.accent==choice;
        button(text(label).size(12)).padding([5,10]).on_press(Message::SelectAccent(choice))
            .style(move |_,status|if selected{theme::primary_button(palette,status)}else{theme::quiet_button(palette,status)})
    };
    let mut colors=column!().spacing(5);
    for set in Accent::PRESETS.chunks(4) {
        let mut line=row!().spacing(5);
        for &(name,value) in set {
            let selected=settings.accent==Accent::Preset(value);
            let swatch=container(space().width(12).height(12)).style(move |_|iced::widget::container::Style{
                background:Some(iced::Color::from_rgb8((value>>16)as u8,(value>>8)as u8,value as u8).into()),
                border:iced::border::rounded(4.0),..Default::default()
            });
            line=line.push(button(row![swatch,text(name).size(11)].spacing(5).align_y(Center))
                .width(Fill).padding([5,5]).on_press(Message::SelectAccent(Accent::Preset(value)))
                .style(move |_,status|if selected{theme::primary_button(palette,status)}else{theme::quiet_button(palette,status)}));
        }
        colors=colors.push(line);
    }
    let valid=Accent::parse_hex(&app.accent_input).is_some();
    let hex=text_input("#RRGGBB",&app.accent_input).size(12).padding([5,8]).width(Fill)
        .on_input(Message::AccentInput).on_submit(Message::ApplyAccent)
        .style(move |_,status|theme::input(palette,status));
    let custom=button(text("Apply hex").size(12)).padding([5,8]).on_press_maybe(valid.then_some(Message::ApplyAccent))
        .style(move |_,status|theme::primary_button(palette,status));
    let hint=if settings.accent==Accent::Windows && app.system_accent.is_none(){"Windows accent unavailable; using theme color."}
        else if !app.accent_input.is_empty() && !valid{"Enter six hexadecimal digits."}
        else{"Accent adapts to theme for readable contrast."};
    let accents=column![text("Accent color").size(theme::TEXT).font(strong()),
        row![mode_button("Theme default",Accent::Theme),mode_button("Windows",Accent::Windows)].spacing(6),
        colors,row![hex,custom].spacing(6).align_y(Center),
        text(hint).size(11).color(palette.muted)].spacing(6);
    let paper=app.viewer.paper_in_right_band(WIDTH+54.0);
    let optical=palette.native_glass && super::popup_glass::available();
    let panel=popover_over(
        palette,paper,optical,
        column![header, container(scrollable(
            column![appearance,rule(palette),accents,rule(palette),places,rule(palette),savings,rule(palette),
                text("Updates are managed manually in Klein Reader.").size(12)].spacing(12).width(Fill)
            ).style(move |_,status|theme::scroller(palette,status)))
            .max_height((app.viewer.viewport().height-65.0).max(110.0))]
            .spacing(10).width(WIDTH).into(),
    );
    super::popup_glass::wrap(panel,app.glass_handle,app.viewer.scale_factor(),5,optical)
}

/// Says that there is a new version, until it is installed or dismissed.
pub fn announcement(app: &App) -> Option<Element<'_, Message>> {
    let palette = app.palette;
    let updates = &app.updates;

    // The settings say the same.
    let available = updates
        .available
        .as_ref()
        .filter(|_| updates.announced && !app.settings_open)?;

    let notes = available
        .installer
        .is_some()
        .then(|| quiet(palette, "What's new", Some(Message::OpenReleasePage)));

    Some(popover(
        palette,
        row![text(announce(available)).size(theme::TEXT)]
            .push(notes)
            .push(install(app, available))
            .push(tool(
                palette,
                Icon::Close,
                "Not now",
                Some(Message::DismissUpdate),
                false,
            ))
            .spacing(8)
            .align_y(Center)
            .into(),
    ))
}

fn announce(available: &Available) -> String {
    let version = available.version;

    if available.installer.is_some() {
        format!("Folio {version} is ready to install.")
    } else {
        format!("Folio {version} is available.")
    }
}

/// Installs the new version, or where Folio cannot, opens its page.
fn install<'a>(app: &App, available: &Available) -> Element<'a, Message> {
    let palette = app.palette;

    let (label, message) = if available.installer.is_none() {
        ("Download", Some(Message::OpenReleasePage))
    } else {
        // Quitting would cut off an export or a print.
        (
            "Restart to update",
            (!app.is_working()).then_some(Message::InstallUpdate),
        )
    };

    button(text(label).size(theme::TEXT_SMALL).font(strong()))
        .padding([5, 10])
        .on_press_maybe(message)
        .style(move |_, status| theme::primary_button(palette, status))
        .into()
}

fn switch<'a>(
    palette: Palette,
    label: &'a str,
    on: bool,
    message: fn(bool) -> Message,
) -> Element<'a, Message> {
    row![
        text(label).size(theme::TEXT).width(Fill),
        toggler(on)
            .size(18)
            .on_toggle(message)
            .style(move |_, status| theme::switch(palette, status)),
    ]
    .spacing(12)
    .align_y(Center)
    .into()
}

fn note<'a>(palette: Palette, note: String) -> Element<'a, Message> {
    text(note)
        .size(theme::TEXT_SMALL)
        .color(palette.muted)
        .width(Fill)
        .into()
}

fn quiet<'a>(palette: Palette, label: &'a str, message: Option<Message>) -> Element<'a, Message> {
    button(text(label).size(theme::TEXT_SMALL))
        .padding([5, 10])
        .on_press_maybe(message)
        .style(move |_, status| theme::quiet_button(palette, status))
        .into()
}

fn rule<'a>(palette: Palette) -> Element<'a, Message> {
    container(space().width(Fill).height(1))
        .style(move |_| theme::rule(palette))
        .into()
}

/// A floating surface. Clicks on it stay off the page beneath.
fn popover(palette: Palette, content: Element<'_, Message>) -> Element<'_, Message> {
    mouse_area(container(content).padding([10,14]).style(move |_|theme::popover(palette)))
        .interaction(mouse::Interaction::Idle).into()
}
fn popover_over(palette:Palette,paper:bool,optical:bool,content:Element<'_,Message>)->Element<'_,Message>{
    mouse_area(
        container(content)
            .padding([10, 14])
            .style(move |_| theme::popover_optical(palette,paper,optical)),
    )
    .on_press(Message::OverlayBlocked).on_release(Message::OverlayBlocked).on_scroll(|_|Message::OverlayBlocked)
    .interaction(mouse::Interaction::Idle)
    .into()
}

#[cfg(test)]
mod tests {
    use iced::Size;

    use super::*;
    use crate::app::Options;

    /// What clicking on a text anywhere in the window does.
    fn click(app: &App, label: &str) -> Vec<String> {
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            Size::new(1180.0, 840.0),
            app.view(),
        );

        ui.click(label).expect("it is there to click on");
        ui.into_messages()
            .map(|message| format!("{message:?}"))
            .collect()
    }

    #[test]
    fn buttons_do_what_they_say() {
        let (mut app, _) = App::boot(Options::default());

        app.updates.announced = true;
        app.updates.available = Some(Available {
            version: "999.0.0".parse().unwrap(),
            installer: None,
        });
        assert_eq!(click(&app, "Download"), ["OpenReleasePage"]);

        app.updates.available = Some(Available {
            version: "999.0.0".parse().unwrap(),
            installer: Some("setup.exe".into()),
        });
        assert_eq!(click(&app, "What's new"), ["OpenReleasePage"]);
        assert_eq!(click(&app, "Restart to update"), ["InstallUpdate"]);

        // Not while there is work it would cut off.
        app.toast = Some(crate::app::Toast {
            text: "Printing:".into(), tone: crate::app::Tone::Info,
            expires: None, progress: Some(0.5),
        });
        assert!(click(&app, "Restart to update").is_empty());
        // Klein's actual settings deliberately do not expose upstream updates.
        app.settings_open = true;
        assert_eq!(click(&app, "Clear"), ["ForgetPlaces"]);
        for theme in Appearance::ALL {
            assert_eq!(click(&app, theme.label()), [format!("SelectTheme({theme:?})")]);
        }
        for (label,value) in Accent::PRESETS{
            assert_eq!(click(&app,label),[format!("SelectAccent(Preset({value}))")]);
        }
        assert_eq!(click(&app,"Windows"),["SelectAccent(Windows)"]);
        assert_eq!(click(&app,"Theme default"),["SelectAccent(Theme)"]);
        let mut ui=iced_test::Simulator::with_size(iced::Settings::default(),Size::new(1180.0,840.0),app.view());
        assert!(ui.find("Restart to update").is_err());
        assert!(ui.find("Check now").is_err());

    }
}

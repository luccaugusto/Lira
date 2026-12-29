mod app;
mod covers;
mod message;
mod mpris;
mod mpv;
mod network;
mod player_bar;
mod queue_panel;
mod screen;
mod secrets;
mod services;
mod theme;
mod widget;

fn main() -> iced::Result {
    iced::application(|| (), update, view).title("Lira").run()
}

fn update(_: &mut (), _: ()) {}

fn view(_: &()) -> iced::Element<'_, (), iced::Theme> {
    iced::widget::space().into()
}

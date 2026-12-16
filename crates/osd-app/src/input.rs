//! Where commands come from: the typed command bar today, speech later.

use std::future::Future;

/// What the island's buttons and the hotkey ask of the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCommand {
    /// The hotkey: open the typed command bar.
    OpenBar,
    /// A line typed in the command bar. Goes to the controller as a final transcript.
    Type(String),
    /// Words from the voice lane: partials revise the live transcript, a final is a command.
    Heard(Speech),
    /// Island Stop / Esc: the same as saying "stop".
    Stop,
    /// Island Confirm / Return: skip the countdown of a staged action.
    Confirm,
    /// Island Undo: put the last action back, if it is still as the agent left it.
    Undo,
    Resume,
    /// The command bar closed on its first Esc. Nothing to do: the overlay hands the keyboard back.
    BarClosed,
    Quit,
}

impl AppCommand {
    pub fn from_island(action: osd_overlay::Action) -> Self {
        use osd_overlay::Action::*;
        match action {
            Cancel => AppCommand::Stop,
            SendNow => AppCommand::Confirm,
            Undo => AppCommand::Undo,
            Resume => AppCommand::Resume,
            Submit(text) => AppCommand::Type(text),
            CloseBar => AppCommand::BarClosed,
            StopRun => AppCommand::Stop,
        }
    }
}

/// Words the user spoke, as the speech-to-text engine revises them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Speech {
    Partial(String),
    Final(String),
}

/// The voice lane plugs in here. An implementation owns the microphone and a local
/// speech-to-text model, and yields revisable transcripts. [`pump`] feeds them to the app.
pub trait VoiceInput: Send + 'static {
    /// The next transcript update, or `None` when the microphone is closed.
    fn next(&mut self) -> impl Future<Output = Option<Speech>> + Send;
}

/// No microphone: waits forever. Used until the voice lane lands.
pub struct NoVoice;

impl VoiceInput for NoVoice {
    async fn next(&mut self) -> Option<Speech> {
        std::future::pending().await
    }
}

/// Forward every transcript update from `voice` until it closes. Finals become typed-style
/// commands; partials are returned to the caller's `on_partial` so the island can show them.
pub async fn pump<V: VoiceInput>(mut voice: V, mut on_speech: impl FnMut(Speech) + Send) {
    while let Some(s) = voice.next().await {
        on_speech(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osd_overlay::Action;

    #[test]
    fn island_buttons_map_to_app_commands() {
        assert_eq!(AppCommand::from_island(Action::Cancel), AppCommand::Stop);
        assert_eq!(AppCommand::from_island(Action::SendNow), AppCommand::Confirm);
        assert_eq!(AppCommand::from_island(Action::Undo), AppCommand::Undo);
        assert_eq!(AppCommand::from_island(Action::Resume), AppCommand::Resume);
    }

    #[test]
    fn the_command_bar_maps_to_app_commands() {
        assert_eq!(AppCommand::from_island(Action::Submit("open notes".into())), AppCommand::Type("open notes".into()));
        assert_eq!(AppCommand::from_island(Action::CloseBar), AppCommand::BarClosed);
        assert_eq!(AppCommand::from_island(Action::StopRun), AppCommand::Stop);
    }

    struct Canned(Vec<Speech>);
    impl VoiceInput for Canned {
        async fn next(&mut self) -> Option<Speech> {
            if self.0.is_empty() { None } else { Some(self.0.remove(0)) }
        }
    }

    #[tokio::test]
    async fn a_voice_source_is_pumped_until_it_closes() {
        let mut got = Vec::new();
        pump(Canned(vec![Speech::Partial("open".into()), Speech::Final("open notes".into())]), |s| got.push(s)).await;
        assert_eq!(got, vec![Speech::Partial("open".into()), Speech::Final("open notes".into())]);
    }
}

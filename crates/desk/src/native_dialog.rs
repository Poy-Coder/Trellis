//! The command worker waits for an explicit choice. The UI never receives a
//! runnable command or performs a launch, and dropping the prompt declines it.
use super::*;
use crate::wake::Prompt;

pub(crate) struct PromptSender {
    tx: mpsc::Sender<Pending>,
    ctx: egui::Context,
}
pub(super) struct Pending {
    prompt: Prompt,
    reply: mpsc::Sender<bool>,
}

impl PromptSender {
    pub(super) fn attach(app: &App, ctx: &egui::Context) -> mpsc::Receiver<Pending> {
        let (tx, rx) = mpsc::channel();
        let _ = app.prompts.set(Self {
            tx,
            ctx: ctx.clone(),
        });
        rx
    }

    pub(crate) fn ask(&self, prompt: Prompt) -> bool {
        let (reply, answer) = mpsc::channel();
        if self.tx.send(Pending { prompt, reply }).is_err() {
            return false;
        }
        self.ctx.request_repaint();
        answer.recv().unwrap_or(false)
    }
}

impl Pending {
    pub(super) fn answer(self, accepted: bool) {
        let _ = self.reply.send(accepted);
    }
    pub(super) fn show(&self, ctx: &egui::Context) -> Option<bool> {
        let p = &self.prompt;
        let mut answer = None;
        let response = modal(ctx, "open-client").show(ctx, |ui| {
            ui.set_width(if p.path.is_some() { 456. } else { 374. });
            if dialog_header(ui, &p.title, Mark::Client(&p.agent)) {
                answer = Some(false);
            }
            ui.colored_label(colors(ui).body, p.note);
            if let Some(path) = &p.path {
                inset(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(130.)
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(path).wrap().selectable(true));
                        });
                });
            }
            let (cancel, accept) = dialog_footer(ui, "稍后", Some(&p.action), false);
            if cancel || accept {
                answer = Some(accept);
            }
        });
        if response.should_close() {
            Some(false)
        } else {
            answer
        }
    }
}

#[cfg(test)]
pub(super) fn sample(prompt: Prompt) -> (Pending, mpsc::Receiver<bool>) {
    let (reply, answer) = mpsc::channel();
    (Pending { prompt, reply }, answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn losing_the_window_never_approves_a_launch() {
        let (tx, rx) = mpsc::channel();
        let bridge = PromptSender {
            tx,
            ctx: egui::Context::default(),
        };
        let worker =
            std::thread::spawn(move || bridge.ask(Prompt::open("workbuddy", "WorkBuddy", false)));
        drop(rx.recv_timeout(Duration::from_secs(2)).unwrap());
        assert!(!worker.join().unwrap());
    }
}

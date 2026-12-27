use iced::futures::SinkExt;
use iced::widget::{button, column, container, row, text, text_input};
use iced::{Alignment, Element, Fill, Task, Theme};
use plume_core::auth::{TwoFactorAction, TwoFactorMethod, TwoFactorRequest};
use plume_core::auth::Account;
use plume_store::GsaAccount;
use rust_i18n::t;
use std::sync::mpsc as std_mpsc;

use crate::appearance;
use crate::screen::components;
use crate::screen::login_error;
use crate::screen::selectable_text;

#[derive(Debug, Clone)]
pub enum Message {
    EmailChanged(String),
    PasswordChanged(String),
    LoginSubmit,
    LoginCancel,
    LoginSuccess(GsaAccount),
    LoginFailed(String),
    TwoFactorCodeChanged(String),
    TwoFactorSubmit,
    TwoFactorCancel,
    SendCodeViaSms(u32),
    RequestTwoFactor {
        sms: bool,
        phones: Vec<(u32, String)>,
        /// Apple rejected the last code; stay on the code screen and say so.
        code_rejected: bool,
    },
    ToggleShowPassword(bool),
    RetryLogin,
    ToggleDetails,
    OpenLink(&'static str),
    ResetAnisette,
}

pub struct LoginForm {
    email: String,
    password: String,
    two_factor_code: String,
    login_error: Option<String>,
    two_factor_error: Option<String>,
    failure: Option<String>,
    show_details: bool,
    /// Set when the user backs out of 2FA, so the resulting failure isn't shown as an error.
    cancelled: bool,
    is_logging_in: bool,
    show_two_factor: bool,
    two_factor_is_sms: bool,
    trusted_phones: Vec<(u32, String)>,
    two_factor_tx: Option<std_mpsc::Sender<Result<TwoFactorAction, String>>>,
    show_password: bool,
    /// Says why the user, who was signed in, has to do it again.
    is_session_replaced: bool,
}

impl LoginForm {
    pub fn new() -> Self {
        Self {
            email: String::new(),
            password: String::new(),
            two_factor_code: String::new(),
            login_error: None,
            two_factor_error: None,
            failure: None,
            show_details: false,
            cancelled: false,
            is_logging_in: false,
            show_two_factor: false,
            two_factor_is_sms: false,
            trusted_phones: Vec::new(),
            two_factor_tx: None,
            show_password: false,
            is_session_replaced: false,
        }
    }

    /// Explains itself if the session of `account` was replaced.
    pub fn for_account(account: Option<&GsaAccount>) -> Self {
        let mut form = Self::new();
        if let Some(account) = account.filter(|account| account.is_session_replaced()) {
            form.email = account.email().clone();
            form.is_session_replaced = true;
        }
        form
    }

    pub fn is_logging_in(&self) -> bool {
        self.is_logging_in
    }

    /// True while an attempt started from this form is in flight or waiting for a 2FA code.
    pub fn is_awaiting_result(&self) -> bool {
        self.is_logging_in || self.show_two_factor
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::EmailChanged(email) => {
                self.email = email;
                Task::none()
            }
            Message::PasswordChanged(password) => {
                self.password = password;
                Task::none()
            }
            Message::ToggleShowPassword(checked) => {
                self.show_password = checked;
                Task::none()
            }
            Message::LoginSubmit => self.start_login(),
            Message::RetryLogin => {
                self.show_two_factor = false;
                self.failure = None;
                self.show_details = false;
                self.start_login()
            }
            Message::RequestTwoFactor {
                sms,
                phones,
                code_rejected,
            } => {
                self.show_two_factor = true;
                self.is_logging_in = false;
                self.two_factor_is_sms = sms;
                self.trusted_phones = phones;
                self.two_factor_code.clear();
                self.login_error = None;
                self.two_factor_error =
                    code_rejected.then(|| t!("login_error_code_rejected").to_string());
                self.failure = None;
                Task::none()
            }
            Message::LoginCancel => {
                self.two_factor_tx = None;
                Task::none()
            }
            Message::LoginSuccess(_account) => {
                self.login_error = None;
                self.two_factor_error = None;
                self.failure = None;
                self.password.clear();
                self.two_factor_tx = None;
                Task::none()
            }
            Message::LoginFailed(error) => {
                self.is_logging_in = false;
                self.two_factor_tx = None;
                if std::mem::take(&mut self.cancelled) {
                    self.show_two_factor = false;
                    self.two_factor_code.clear();
                    self.two_factor_error = None;
                    return Task::none();
                }
                let kind = login_error::classify(&error);
                if kind == login_error::LoginErrorKind::WrongCode && self.show_two_factor {
                    // Stay on the 2FA screen, show the card there.
                    self.failure = Some(error);
                    self.show_details = false;
                    self.login_error = None;
                    self.two_factor_error = None;
                } else {
                    // Return to the credentials view so the card and its button make sense.
                    self.show_two_factor = false;
                    self.two_factor_code.clear();
                    self.failure = Some(error);
                    self.show_details = false;
                    self.login_error = None;
                    self.two_factor_error = None;
                }
                Task::none()
            }
            Message::TwoFactorCodeChanged(code) => {
                self.two_factor_code = code;
                self.two_factor_error = None;
                Task::none()
            }
            Message::TwoFactorSubmit => {
                let code = self.two_factor_code.trim().to_string();
                if code.is_empty() {
                    self.two_factor_error = Some(t!("login_error_code_required").to_string());
                    return Task::none();
                }

                // The attempt is over once it failed; only the card's Try again can restart it.
                let Some(tx) = &self.two_factor_tx else {
                    return Task::none();
                };
                let _ = tx.send(Ok(TwoFactorAction::SubmitCode(code)));
                self.is_logging_in = true;
                Task::none()
            }
            Message::SendCodeViaSms(phone_id) => {
                if let Some(tx) = &self.two_factor_tx {
                    let _ = tx.send(Ok(TwoFactorAction::SendSms(phone_id)));
                }
                self.two_factor_error = None;
                self.is_logging_in = true;
                Task::none()
            }
            Message::TwoFactorCancel => {
                if let Some(tx) = self.two_factor_tx.take() {
                    let _ = tx.send(Err(t!("login_error_cancelled").to_string()));
                    self.cancelled = true;
                }
                self.show_two_factor = false;
                self.two_factor_code.clear();
                self.failure = None;
                Task::none()
            }
            Message::ToggleDetails => {
                self.show_details = !self.show_details;
                Task::none()
            }
            Message::OpenLink(url) => {
                let _ = open::that(url);
                Task::none()
            }
            Message::ResetAnisette => {
                // No-op in the form; parents handle it (onboarding -> root confirm dialog,
                // settings sheet -> root confirm dialog).
                Task::none()
            }
        }
    }

    fn start_login(&mut self) -> Task<Message> {
        if self.email.trim().is_empty() || self.password.is_empty() {
            self.login_error = Some(t!("login_error_credentials").to_string());
            return Task::none();
        }

        self.is_logging_in = true;
        self.show_two_factor = false;
        self.cancelled = false;
        self.login_error = None;
        self.two_factor_error = None;
        self.failure = None;
        self.show_details = false;
        let email = self.email.trim().to_string();
        let password = self.password.clone();

        let (tx, rx) = std_mpsc::channel::<Result<TwoFactorAction, String>>();
        self.two_factor_tx = Some(tx);

        Task::run(Self::perform_login(email, password, rx), |msg| msg)
    }

    /// How wide the box around the form may be: an error needs room beside it.
    pub fn max_width(&self, without_error: f32) -> f32 {
        if self.failure.is_some() {
            appearance::CONTENT_MAX_WIDTH
        } else {
            without_error
        }
    }

    /// `cancel_label` adds a secondary button beside the main one (Cancel in the sheet, Back in onboarding).
    pub fn view(&self, cancel_label: Option<String>) -> Element<'_, Message> {
        let title = text(if self.show_two_factor {
            t!("login_two_fa")
        } else if self.is_session_replaced {
            t!("progress_sign_in_again")
        } else {
            t!("login_title")
        })
            .font(appearance::bold_font())
            .size(appearance::FONT_SUBHEAD);

        let body: Element<'_, Message> = if self.show_two_factor {
            self.view_two_factor()
        } else {
            self.view_login()
        };

        // Button row: cancel/back on the left, primary action on the right.
        let mut buttons = row![container(text("")).width(Fill),]
            .spacing(appearance::SPACE_S)
            .align_y(Alignment::Center);

        if let Some(cancel_label) = cancel_label {
            let cancel_msg = if self.show_two_factor {
                Message::TwoFactorCancel
            } else {
                Message::LoginCancel
            };
            buttons = buttons.push(
                button(text(cancel_label))
                    .on_press(cancel_msg)
                    .style(appearance::s_button),
            );
        }

        let submit = if !self.show_two_factor {
            let label = if self.is_logging_in {
                t!("login_loading")
            } else {
                t!("login_submit")
            };
            Some((label, (!self.is_logging_in).then_some(Message::LoginSubmit)))
        } else if self.failure.is_none() {
            let label = if self.is_logging_in {
                t!("login_verifying")
            } else {
                t!("login_verify")
            };
            let can_verify = !self.is_logging_in && self.two_factor_tx.is_some();
            Some((label, can_verify.then_some(Message::TwoFactorSubmit)))
        } else {
            // A failed attempt takes no more codes: the error's Try again starts a new one.
            None
        };
        buttons = buttons.push(submit.map(|(label, on_press)| {
            button(text(label))
                .on_press_maybe(on_press)
                .style(appearance::p_button)
        }));

        let form = column![title, body, buttons,]
            .spacing(appearance::SPACE_L)
            .width(Fill);

        // Beside the form and not under it, where both would not fit in the window.
        match &self.failure {
            Some(raw) => row![form, self.view_failure(raw)]
                .spacing(appearance::SPACE_XL)
                .into(),
            None => form.into(),
        }
    }

    fn view_login(&self) -> Element<'_, Message> {
        let email_input = text_input("name@example.com", &self.email)
            .style(appearance::s_text_input)
            .on_input(Message::EmailChanged)
            .padding(appearance::SPACE_S)
            .width(Fill);

        let mut password_input = text_input(t!("login_password_placeholder"), &self.password)
            .style(appearance::s_text_input)
            .on_input(Message::PasswordChanged)
            .secure(!self.show_password)
            .padding(appearance::SPACE_S)
            .width(Fill);
        if !self.is_logging_in {
            password_input = password_input.on_submit(Message::LoginSubmit);
        }

        let show_password_checkbox = components::check(
            self.show_password,
            t!("login_show_password").to_string(),
            Message::ToggleShowPassword,
        );

        let email_field =
            components::field(t!("login_email").to_string(), None, email_input.into());

        let mut password_field_content =
            column![password_input, show_password_checkbox].spacing(appearance::SPACE_S);

        if let Some(error) = &self.login_error {
            password_field_content = password_field_content.push(components::copyable_error(
                error.clone(),
                appearance::FONT_BODY,
            ));
        }

        let password_field = components::field(
            t!("login_password").to_string(),
            None,
            password_field_content.into(),
        );

        column![
            self.is_session_replaced
                .then(|| text(t!("login_session_replaced"))),
            text(t!("login_only_set_to_fruit"))
                .size(appearance::FONT_CAPTION)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                }),
            email_field,
            password_field,
        ]
        .spacing(appearance::SPACE_M)
        .into()
    }

    fn view_two_factor(&self) -> Element<'_, Message> {
        let mut code_input = text_input(
            t!("login_verification_code_placeholder"),
            &self.two_factor_code,
        )
        .style(appearance::s_text_input)
        .on_input(Message::TwoFactorCodeChanged)
        .padding(appearance::SPACE_S)
        .width(Fill);
        if !self.is_logging_in {
            code_input = code_input.on_submit(Message::TwoFactorSubmit);
        }

        let description = if self.two_factor_is_sms {
            t!("login_two_fa_sms_desc")
        } else {
            t!("login_two_fa_desc")
        };

        let latest_hint = text(t!("login_two_fa_latest_hint"))
            .size(appearance::FONT_CAPTION)
            .style(|theme: &Theme| text::Style {
                color: Some(appearance::muted_text(theme)),
            });
        let error = self
            .two_factor_error
            .as_ref()
            .map(|error| components::copyable_error(error.clone(), appearance::FONT_BODY));

        let mut content =
            column![column![text(description), code_input, latest_hint, error]
                .spacing(appearance::SPACE_S)]
            .spacing(appearance::SPACE_M);

        if !self.trusted_phones.is_empty() {
            content = content.push(
                text(t!("login_no_code"))
                    .size(appearance::FONT_CAPTION)
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::muted_text(theme)),
                    }),
            );
            for (id, last_two) in &self.trusted_phones {
                let label = if last_two.is_empty() {
                    t!("login_send_sms").to_string()
                } else {
                    format!("{} \u{2022}\u{2022}{}", t!("login_send_sms"), last_two)
                };
                let sms_button = button(text(label).size(appearance::FONT_CAPTION))
                    .on_press_maybe(if self.is_logging_in {
                        None
                    } else {
                        Some(Message::SendCodeViaSms(*id))
                    })
                    .style(appearance::s_button);
                content = content.push(sms_button);
            }
        }

        content.into()
    }

    fn view_failure(&self, raw: &str) -> Element<'_, Message> {
        let kind = login_error::classify(raw);
        let troubleshooting = login_error::troubleshooting(kind, raw);

        let title = text(troubleshooting.title)
            .font(appearance::bold_font())
            .size(appearance::FONT_BODY)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.seed().danger),
            });

        let summary = text(troubleshooting.summary).size(appearance::FONT_BODY);

        let things_to_try = text(t!("login_trouble_things_to_try"))
            .font(appearance::bold_font())
            .size(appearance::FONT_CAPTION);

        let mut steps_column = column![].spacing(appearance::SPACE_XS);
        for (i, step) in troubleshooting.steps.iter().enumerate() {
            let number = text(format!("{}.", i + 1))
                .size(appearance::FONT_BODY)
                .width(18)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::muted_text(theme)),
                });
            let mut step_body = column![text(step.clone()).size(appearance::FONT_BODY)]
                .spacing(appearance::SPACE_XS)
                .width(Fill);
            // The link sits under the step that mentions it, so "check the status page"
            // is directly followed by the page itself.
            if troubleshooting.link_step == Some(i)
                && let Some((label, url)) = &troubleshooting.link {
                    step_body = step_body.push(link_button(label.clone(), url));
                }
            steps_column = steps_column.push(row![number, step_body].spacing(appearance::SPACE_S));
        }

        let mut actions = row![].spacing(appearance::SPACE_S);

        // On the first page, the form's own button tries again.
        if self.show_two_factor {
            actions = actions.push(
                button(text(t!("login_trouble_try_again")))
                    .on_press(Message::RetryLogin)
                    .style(appearance::p_button),
            );
        }

        if troubleshooting.offer_reset_anisette {
            actions = actions.push(
                button(text(t!("settings_reset_adi")))
                    .on_press(Message::ResetAnisette)
                    .style(appearance::s_button),
            );
        }

        if let (Some((label, url)), None) = (&troubleshooting.link, troubleshooting.link_step) {
            let (label, url) = (label.clone(), *url);
            actions = actions.push(
                button(text(format!("{} \u{2197}", label)))
                    .on_press(Message::OpenLink(url))
                    .style(appearance::s_button),
            );
        }

        let details_label = if self.show_details {
            t!("login_trouble_hide_details")
        } else {
            t!("login_trouble_show_details")
        };
        let details_toggle = button(text(details_label).size(appearance::FONT_CAPTION))
            .on_press(Message::ToggleDetails)
            .style(|theme: &Theme, _status| iced::widget::button::Style {
                background: None,
                text_color: appearance::muted_text(theme),
                border: iced::Border::default(),
                shadow: iced::Shadow::default(),
                snap: false,
            })
            .padding(0);

        let mut card_content = column![title, summary].spacing(appearance::SPACE_M);
        if troubleshooting.suspect_password {
            card_content = card_content
                .push(text(t!("login_trouble_check_password")).font(appearance::bold_font()));
        }
        card_content = card_content.push(things_to_try).push(steps_column);
        if self.show_two_factor || troubleshooting.offer_reset_anisette {
            card_content = card_content.push(actions);
        }
        card_content = card_content.push(details_toggle);

        if self.show_details {
            let details_text = selectable_text::selectable_text(raw)
                .size(appearance::FONT_CAPTION);
            card_content = card_content.push(details_text);
        }

        // Error card: danger-tinted background at low alpha, danger border, RADIUS_L corners.
        container(card_content)
            .padding(appearance::SPACE_L)
            .width(Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(iced::Background::Color(
                    theme.seed().danger.scale_alpha(0.08),
                )),
                border: iced::Border {
                    width: 1.0,
                    color: theme.seed().danger.scale_alpha(0.4),
                    radius: appearance::RADIUS_L.into(),
                },
                ..Default::default()
            })
            .into()
    }

    fn perform_login(
        email: String,
        password: String,
        two_factor_rx: std_mpsc::Receiver<Result<TwoFactorAction, String>>,
    ) -> impl iced::futures::Stream<Item = Message> {
        iced::stream::channel(
            10,
            move |mut output: futures::channel::mpsc::Sender<Message>| async move {
                let (bridge_tx, mut bridge_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
                let email_clone = email.clone();

                std::thread::spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();

                    let anisette_config = plume_store::anisette_configuration();

                    let account_result = rt.block_on(Account::login(
                        || Ok((email_clone.clone(), password.clone())),
                        |request: TwoFactorRequest| {
                            let phones = request
                                .trusted_phone_numbers
                                .iter()
                                .map(|p| (p.id, p.last_two_digits.clone()))
                                .collect();
                            let sms = request.method == TwoFactorMethod::Sms;
                            let _ = bridge_tx.send(Message::RequestTwoFactor {
                                sms,
                                phones,
                                code_rejected: request.previous_code_rejected,
                            });

                            match two_factor_rx.recv() {
                                Ok(result) => result,
                                Err(_) => Err(t!("login_error_two_factor_cancelled").to_string()),
                            }
                        },
                        anisette_config,
                    ));

                    let final_msg = match account_result {
                        Ok(account) => {
                            match rt.block_on(plume_store::account_from_session(
                                email_clone.clone(),
                                account,
                            )) {
                                Ok(gsa) => Message::LoginSuccess(gsa),
                                Err(e) => {
                                    log::warn!(
                                        "Sign-in failed after Apple login (account setup): {e}"
                                    );
                                    Message::LoginFailed(e.to_string())
                                }
                            }
                        }
                        Err(e) => {
                            log::warn!("Sign-in failed during Apple login: {e}");
                            Message::LoginFailed(e.to_string())
                        }
                    };
                    let _ = bridge_tx.send(final_msg);
                });

                while let Some(msg) = bridge_rx.recv().await {
                    let _ = output.send(msg).await;
                }
            },
        )
    }
}

/// Underlined-looking text link in the theme's primary color that opens `url` in the browser.
fn link_button<'a>(label: String, url: &'static str) -> Element<'a, Message> {
    button(text(format!("{label} \u{2197}")).size(appearance::FONT_CAPTION))
        .on_press(Message::OpenLink(url))
        .padding(0)
        .style(|theme: &Theme, status| iced::widget::button::Style {
            background: None,
            text_color: match status {
                iced::widget::button::Status::Hovered => theme.seed().primary.scale_alpha(0.75),
                _ => theme.seed().primary,
            },
            border: iced::Border::default(),
            shadow: iced::Shadow::default(),
            snap: false,
        })
        .into()
}

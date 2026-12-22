use super::*;

impl Workspace {
    pub(crate) fn smoke_new_session(&mut self) {
        let mut form = Form::new(Kind::Serial, 1);
        form.ports = Some(Ok(Vec::new()));
        self.prompt = Some(form.prompt());
        // Deliberately invalid on every platform.
        self.insert("COM4097");
    }
    pub(crate) fn smoke_choose_port(&mut self, cx: &mut Context<Self>) {
        let Some(Prompt {
            mode: Mode::Connect(f),
            value,
        }) = &mut self.prompt
        else {
            panic!("serial validation must keep form")
        };
        assert_eq!(value, "COM4097");
        assert!(f.error.is_some());
        f.ports = Some(Ok(["COM2", "COM10"]
            .into_iter()
            .map(|name| ports::Port {
                name: name.into(),
                present: name == "COM2",
                description: Some("USB-SERIAL CH340".into()),
            })
            .collect()));
        f.change(Intent::Port("COM10".into()), value);
        assert_eq!(value, "COM10");
        assert!(f.error.is_none());
        f.change(Intent::Baud(1_500_000), value);
        f.change(Intent::Advanced, value);
        f.change(Intent::SaveToggle, value);
        self.insert("RK3566 设备");
        self.session_action(Intent::Focus(Field::Group), cx);
        self.insert("实验室/串口");
    }
    pub(crate) fn smoke_cancel_opening(&mut self, cx: &mut Context<Self>) {
        self.prompt = Some(Form::new(Kind::Ssh, 1).prompt());
        self.insert("test@localhost:2222");
        let count = self.tabs.len();
        self.launch_from_form(|s| s.launch("fixture".into(), Err("PTY unavailable".into()), cx));
        assert_eq!(self.tabs.len(), count);
        assert!(
            matches!(&self.prompt, Some(Prompt { mode: Mode::Connect(f), value })
            if value == "test@localhost:2222" && f.error.as_deref() == Some("PTY unavailable"))
        );
        self.prompt = Some(Form::new(Kind::Telnet, 1).prompt());
        self.insert("board.invalid");
        self.paste_text("x".repeat(1024 * 1024 + 1));
        assert!(
            matches!(&self.prompt, Some(Prompt {mode: Mode::Connect(form), value})
            if value == "board.invalid" && form.error.is_some())
        );
        let mut saving = Form::new(Kind::Telnet, 1);
        saving.busy = form::Busy::Saving;
        self.prompt = Some(saving.prompt());
        self.session_action(Intent::Cancel, cx);
        assert!(self.session_saving(), "cannot dismiss a save in progress");
        let mut opening = Form::new(Kind::Telnet, 1);
        opening.busy = form::Busy::Opening;
        let id = Rc::downgrade(&opening.id);
        self.prompt = Some(opening.prompt());
        assert!(!self.session_saving());
        assert!(self.same_form(&id));
        self.session_action(Intent::Cancel, cx);
        assert!(!self.session_open());
        self.new_session(Kind::Telnet, cx);
        assert!(
            !self.same_form(&id),
            "late result must not attach to next dialog"
        );
        self.session_action(Intent::Cancel, cx);
    }
    pub(crate) fn smoke_save_telnet(&mut self, edit: Option<Device>, cx: &mut Context<Self>) {
        if let Some(device) = edit {
            self.edit_device(device, cx);
            self.session_action(Intent::Focus(Field::TelnetPort), cx);
            self.insert("2323");
        } else {
            self.new_session(Kind::Telnet, cx);
            self.insert("board.invalid");
            self.session_action(Intent::SaveToggle, cx);
            self.insert("测试板");
            self.session_action(Intent::Focus(Field::Group), cx);
            self.insert("实验室/设备");
        }
        self.session_action(Intent::Save, cx);
    }

    pub(crate) fn smoke_ssh_page(&mut self, cx: &mut Context<Self>) {
        self.session_action(Intent::Page(Kind::Ssh), cx);
        self.insert("test@localhost:2222");
        self.session_action(Intent::SaveToggle, cx);
        self.insert("主机名称");
    }
}

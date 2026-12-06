use super::*;

fn bare() -> (State, mpsc::UnboundedReceiver<Job>, Arc<crate::tasks::Session>) {
    let (session, tasks) = crate::tasks::Session::new();
    let (jobs, queue) = mpsc::unbounded_channel();
    let (view, _) = watch::channel(Arc::new(View::default()));
    let (notes, _) = broadcast::channel(1);
    let (clients, _) = watch::channel(None);
    (State::new(jobs, Outlets { view, notes, clients }, None, tasks), queue, session)
}

    #[tokio::test]
    async fn reconnect_discards_old_completion_as_cancelled() {
        let (mut state, mut queue, _session) = bare();
        let (tx, rx) = oneshot::channel();
        let mut reply = crate::commands::Reply::new(tx);
        state.later(async {}, move |_, _| reply.send(Ok(json!({"ok":true}))));
        state.generation += 1;
        let job = tokio::time::timeout(Duration::from_secs(2), queue.recv()).await.unwrap().unwrap();
        job(&mut state);
        assert!(rx.await.unwrap().unwrap_err().contains("cancelled"));
    }

    #[test]
    fn records_show_their_word_program_and_plain_title() {
        let r = normalize(json!({"address": "t1", "status": {"state": "working", "app": "claude-code"}, "title": "\u{2819} fix", "argv": ["zsh"]}));
        assert_eq!(r["status"], "working");
        assert_eq!(r["program"]["key"], "claude");
        assert_eq!(r["report"]["app"], "claude-code");
        assert_eq!(r["title"], "fix");
        let shell = normalize(json!({"address": "t2", "argv": ["/bin/zsh"], "foreground": {"argv": ["vim", "x"]}}));
        assert_eq!(shell["program"]["key"], "vim");
        assert!(shell["status"].is_null());
    }

    #[test]
    fn folders_are_asked_again_only_when_the_answer_could_change() {
        let last = FolderCheck { at: Instant::now(), cwd: "/a".into(), busy: true, repo: true };
        assert!(recheck(None, "/a", false, true));
        assert!(recheck(Some(&last), "/b", true, true));
        assert!(recheck(Some(&last), "/a", false, true));
        assert!(!recheck(Some(&last), "/a", true, true));
    }

    #[test]
    fn early_launch_failures_show_exit_code_and_last_output_lines() {
        let mut record = json!({"reason":"exited", "exit_code":127, "created_ms":1000, "finished_ms":3000});
        assert_eq!(launch_failure(&record, "old\none\ntwo\nthree\nfour\nfive\n\n").as_deref(), Some("Exit code 127\none\ntwo\nthree\nfour\nfive"));
        assert_eq!(launch_failure(&record, "").as_deref(), Some("Exit code 127"));
        record["exit_code"] = 0.into();
        assert!(launch_failure(&record, "").is_none());
        record["exit_code"] = 1.into();
        record["finished_ms"] = 3001.into();
        assert!(launch_failure(&record, "").is_none());
        record["finished_ms"] = 2000.into();
        record["reason"] = "killed".into();
        assert!(launch_failure(&record, "").is_none());
        assert!(launch_failure(&Value::Null, "").is_none());
    }

#[tokio::test]
async fn names_given_here_outlast_another_screen_adopting_first() {
    let (mut state, _queue, _session) = bare();
    let layout = |space: &str, tab: &str| {
        let mut model = Model::default();
        model.add_space("spnova", space, "/tmp/example", Tab::new("tbnova", tab, "pnova", "t1"));
        mirror::Document::capture(&model, None)
    };
    let names = |s: &State| (s.model.space("spnova").unwrap().name.clone(), s.model.tab("tbnova").unwrap().name.clone());
    state.documents.insert(String::new(), Slot::default());
    state.documents_updated(None, vec![(String::new(), Outcome::Read(mirror::Document::default(), 1))]);
    state.model.add_space("spnova", "nova", "/tmp/example", Tab::new("tbnova", "nova", "pnova", "t1"));
    state.name_made("spnova", "nova");
    state.name_made("tbnova", "nova");

    // The desktop adopted its terminal before this screen's write: unnamed there.
    state.documents_updated(None, vec![(String::new(), Outcome::Conflict(layout("", ""), 2))]);
    assert_eq!(names(&state), ("nova".into(), "nova".into()));

    // Written with them: a name chosen elsewhere afterwards is that screen's to give.
    state.documents_updated(None, vec![(String::new(), Outcome::Written(layout("nova", "nova"), 3))]);
    state.documents_updated(None, vec![(String::new(), Outcome::Read(layout("", "ops"), 4))]);
    assert_eq!(names(&state), (String::new(), "ops".into()));
}

#[test]
fn a_terminal_s_folder_is_its_program_s_else_where_it_started() {
    let folder = |t: Value| normalize(t)["folder"].clone();
    assert_eq!(folder(json!({"cwd": "/tmp/example/space", "foreground": {"cwd": "/tmp/example/bots/nova"}})), "/tmp/example/bots/nova");
    assert_eq!(folder(json!({"cwd": "/tmp/example/space", "foreground": {"cwd": ""}})), "/tmp/example/space");
    assert_eq!(folder(json!({"cwd": "/tmp/example/space"})), "/tmp/example/space");
    assert_eq!(folder(json!({})), Value::Null);
}

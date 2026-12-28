//! F, W and Shift+M: the film by itself, writing new lines and setting
//! where they end.

use super::*;

/// Opens the window with line d (8.0 s, pre-roll from 6.0) selected.
fn on_d(cx: &mut TestAppContext, prepare: impl FnOnce(&Path)) -> Fixture {
    let f = open_with(cx, &[(DEVICE, 48_000)], prepare);
    press(cx, f.window, &["down", "down", "down"]);
    f
}

/// Presses F at host 200: the film plays from its start at host 200.3.
fn play_film(cx: &mut TestAppContext, f: &Fixture) {
    f.media.set_now(200.0);
    press(cx, f.window, &["f"]);
    frame(cx, f.window);
    assert!(playing(cx, f), "{}", message(cx, &f.view));
}

fn playing(cx: &mut TestAppContext, f: &Fixture) -> bool {
    f.view.read_with(cx, |view, _| view.recorder.is_playing())
}

/// The film time on screen.
fn film_now(cx: &mut TestAppContext, f: &Fixture) -> f64 {
    f.view
        .read_with(cx, |view, _| view.recorder.film_now_s(&*view.media))
}

fn new_line_at(cx: &mut TestAppContext, f: &Fixture) -> Option<f64> {
    f.view.read_with(cx, |view, _| view.new_line_at())
}

fn type_text(cx: &mut TestAppContext, f: &Fixture, text: &str) {
    act(cx, f.window, |window, cx| window.input(text, cx));
}

fn script_text(f: &Fixture) -> String {
    fs::read_to_string(f.dir.join("script.toml")).expect("script")
}

fn current_line(cx: &mut TestAppContext, f: &Fixture) -> Option<String> {
    f.view
        .read_with(cx, |view, _| view.line_id().map(str::to_owned))
}

/// A project as `init` makes it: no lines.
fn empty_script(dir: &Path) {
    fs::write(
        dir.join("script.toml"),
        "# Takewise script: one [[line]] table per line to speak.\n",
    )
    .expect("script");
}

#[gpui_kit::test]
fn f_plays_the_film_by_itself_and_leaves_it_where_it_stops(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    frame(cx, f.window);
    let captures = f.media.0.borrow().captures;
    play_film(cx, &f);
    let (film_s, host_s) = last_play(&f);
    assert!(
        close(film_s, 6.0) && close(host_s, 200.3),
        "{film_s} {host_s}"
    );
    f.media.set_now(205.3);
    frame(cx, f.window);
    assert!(close(film_now(cx, &f), 11.0), "{}", film_now(cx, &f));
    {
        let fake = f.media.0.borrow();
        assert_eq!(fake.film_gain_db, Some(-12.0), "at the film's level");
        assert!(!fake.muted);
        assert!(fake.opened_takes.is_empty(), "no take is needed");
        assert_eq!(fake.captures, captures, "no capture is opened");
        assert!(fake.sink.is_some(), "the meter's capture goes on");
    }

    press(cx, f.window, &["f"]);
    assert!(!playing(cx, &f));
    assert!(close(film_now(cx, &f), 11.0), "{}", film_now(cx, &f));
    let seek = f.media.0.borrow().seeks.last().copied().expect("a seek");
    assert!(close(seek, 11.0), "{seek}");
    assert_eq!(recorded(&f.dir), []);

    // F plays from the line's pre-roll again; another line rests the film
    // at that line.
    play_film(cx, &f);
    assert!(close(last_play(&f).0, 6.0));
    press(cx, f.window, &["up"]); // c: 1.5 s
    assert!(!playing(cx, &f));
    assert!(close(film_now(cx, &f), 0.0), "{}", film_now(cx, &f));
}

#[gpui_kit::test]
fn f_needs_no_microphone(cx: &mut TestAppContext) {
    let f = open(cx, &[]);
    f.media.0.borrow_mut().mic = tw::MicPermission::Denied;
    play_film(cx, &f);
    f.media.set_now(203.0);
    press(cx, f.window, &["f"]);
    assert_eq!(f.media.0.borrow().captures, 0);
}

#[gpui_kit::test]
fn f_plays_only_through_the_projects_output(cx: &mut TestAppContext) {
    let f = open_with(cx, &[(DEVICE, 48_000)], |dir| {
        tw::set_route(dir, None, Some("Unplugged Phones")).expect("route");
    });
    f.media.set_now(200.0);
    press(cx, f.window, &["f"]);
    frame(cx, f.window);
    assert!(!playing(cx, &f));
    let shown = message(cx, &f.view);
    assert!(shown.contains("Unplugged Phones"), "{shown}");
    assert_eq!(f.media.0.borrow().audible, []);
}

#[gpui_kit::test]
fn the_film_ends_by_itself_and_goes_back_to_the_line(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.set_now(214.2); // film 19.9 of 20
    frame(cx, f.window);
    assert!(playing(cx, &f));
    f.media.set_now(214.4);
    frame(cx, f.window);
    assert!(!playing(cx, &f));
    assert!(close(film_now(cx, &f), 6.0), "{}", film_now(cx, &f));

    // A film a little shorter than measured halts before its end.
    play_film(cx, &f);
    f.media.set_now(214.2);
    frame(cx, f.window);
    f.media.0.borrow_mut().timebase = Some(Timebase {
        rate: 0.0,
        film_anchor_s: 19.85,
        host_anchor_s: 214.2,
    });
    frame(cx, f.window);
    assert!(!playing(cx, &f));
}

#[gpui_kit::test]
fn a_film_that_does_not_start_says_so(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.0.borrow_mut().timebase = Some(Timebase {
        rate: 0.0,
        film_anchor_s: 6.0,
        host_anchor_s: 200.0,
    });
    f.media.set_now(201.4);
    frame(cx, f.window);
    assert!(!playing(cx, &f));
    let shown = message(cx, &f.view);
    assert!(shown.contains("did not start"), "{shown}");
}

#[gpui_kit::test]
fn w_writes_a_line_where_the_film_is(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.set_now(205.5128);
    press(cx, f.window, &["w"]);
    assert!(!playing(cx, &f), "W stops the film");
    assert_eq!(new_line_at(cx, &f), Some(11.213), "to the millisecond");
    frame(cx, f.window); // the field is drawn
    assert_eq!(
        crate::window::prompter::new_line_label(11.213),
        "New line at 0:11.2 · Enter saves · Esc cancels"
    );
    // Not the current line's words, which are not being edited.
    f.view.read_with(cx, |view, _| {
        assert_eq!(view.prompter_text(), None);
        assert_eq!(view.prompter_cues(), (None, None));
    });
    // The keys type into the field.
    type_text(cx, &f, "The film works fine.");
    press(cx, f.window, &["enter"]);

    let line = "\n[[line]]\nid = \"the-film-works-fine\"\nstart = 11.213\n\
                text = \"The film works fine.\"\n";
    assert_eq!(script_text(&f), format!("{SCRIPT}{line}"));
    assert_eq!(
        current_line(cx, &f).as_deref(),
        Some("the-film-works-fine"),
        "the new line is the current one"
    );
    assert_eq!(new_line_at(cx, &f), None);
    assert_eq!(
        message(cx, &f.view),
        "Added the-film-works-fine at 0:11.2. \
         Play the film (F) and press ⇧M where it should end."
    );
    assert!(close(film_now(cx, &f), 9.213), "{}", film_now(cx, &f));
    // The keys work again, for the new line.
    play_film(cx, &f);
    assert!(close(last_play(&f).0, 9.213));
}

#[gpui_kit::test]
fn w_stops_a_take_played_in_context(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    record_take(cx, &f);
    f.media.set_now(200.0);
    press(cx, f.window, &["p"]);
    frame(cx, f.window);
    f.media.set_now(203.3); // film 9.0
    press(cx, f.window, &["w"]);
    assert!(!playing(cx, &f));
    assert_eq!(new_line_at(cx, &f), Some(9.0));
    press(cx, f.window, &["escape"]);
    assert_eq!(script_text(&f), SCRIPT);
}

#[gpui_kit::test]
fn a_stalled_film_starts_the_line_where_it_really_is(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.set_now(203.0);
    frame(cx, f.window);
    // Scheduled, the film would be at 10.7; it stalled and is at 9.5.
    f.media.0.borrow_mut().timebase = Some(Timebase {
        rate: 1.0,
        film_anchor_s: 9.5,
        host_anchor_s: 205.0,
    });
    f.media.set_now(205.0);
    press(cx, f.window, &["w"]);
    assert_eq!(new_line_at(cx, &f), Some(9.5));
}

#[gpui_kit::test]
fn esc_writes_nothing(cx: &mut TestAppContext) {
    let f = on_d(cx, |dir| {
        tw::set_line_field(dir, "d", Field::End(Some(10.0)), None).expect("end");
    });
    let before = script_text(&f);
    // Nothing plays and F stopped nothing: the end of d's slot.
    press(cx, f.window, &["w"]);
    assert_eq!(new_line_at(cx, &f), Some(10.0));
    assert!(close(film_now(cx, &f), 10.0), "the film shows the start");
    type_text(cx, &f, "Never mind.");
    press(cx, f.window, &["escape"]);
    assert_eq!(new_line_at(cx, &f), None);
    assert_eq!(script_text(&f), before);
    assert_eq!(current_line(cx, &f).as_deref(), Some("d"));
    assert!(close(film_now(cx, &f), 6.0), "the film is at d again");

    // An empty line is not saved either.
    press(cx, f.window, &["w", "enter"]);
    assert_eq!(message(cx, &f.view), "A line's text cannot be empty.");
    assert_eq!(new_line_at(cx, &f), Some(10.0), "the field stays");
    assert_eq!(script_text(&f), before);
}

#[gpui_kit::test]
fn w_uses_the_place_f_left_until_the_line_is_recorded(cx: &mut TestAppContext) {
    let f = on_d(cx, |dir| {
        tw::set_line_field(dir, "d", Field::End(Some(10.0)), None).expect("end");
    });
    play_film(cx, &f);
    f.media.set_now(206.3); // film 12.0
    press(cx, f.window, &["f", "w"]);
    assert_eq!(new_line_at(cx, &f), Some(12.0));
    // Esc leaves the film there, so W opens the same place again.
    press(cx, f.window, &["escape", "w"]);
    assert_eq!(new_line_at(cx, &f), Some(12.0));
    press(cx, f.window, &["escape"]);
    record_take(cx, &f);
    assert!(close(film_now(cx, &f), 6.0), "{}", film_now(cx, &f));
    press(cx, f.window, &["w"]);
    assert_eq!(new_line_at(cx, &f), Some(10.0), "the slot's end again");
}

#[gpui_kit::test]
fn w_says_why_a_line_cannot_start_there(cx: &mut TestAppContext) {
    let f = open(cx, &[(DEVICE, 48_000)]);
    // a's slot ends where b starts.
    press(cx, f.window, &["w"]);
    let shown = message(cx, &f.view);
    assert!(
        shown.starts_with("b already starts at 0:01.0.") && shown.contains("press W"),
        "{shown}"
    );
    assert_eq!(new_line_at(cx, &f), None);
    // d's slot runs to the film's end.
    press(cx, f.window, &["down", "down", "down", "w"]);
    let shown = message(cx, &f.view);
    assert!(
        shown.starts_with("No line can start at 0:20.0: the film ends at 0:20.0."),
        "{shown}"
    );
    assert_eq!(new_line_at(cx, &f), None);
}

#[gpui_kit::test]
fn f_and_w_wait_for_a_take_to_end(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    begin(cx, &f, 100.0);
    press(cx, f.window, &["f", "w"]);
    f.view.read_with(cx, |view, _| {
        assert!(view.recorder.is_recording());
        assert!(view.editing.is_none());
    });
    let shown = message(cx, &f.view);
    assert!(shown.contains("between takes"), "{shown}");
    f.media.set_now(100.5);
    press(cx, f.window, &["space"]);
    assert_eq!(recorded(&f.dir).len(), 1);
    assert_eq!(script_text(&f), SCRIPT);
}

#[gpui_kit::test]
fn a_line_inside_another_slot_is_saved_and_said(cx: &mut TestAppContext) {
    let f = on_d(cx, |dir| {
        tw::set_line_field(dir, "d", Field::End(Some(15.0)), None).expect("end");
    });
    play_film(cx, &f);
    f.media.set_now(206.3); // film 12.0
    press(cx, f.window, &["w"]);
    type_text(cx, &f, "Over d.");
    press(cx, f.window, &["enter"]);
    let shown = message(cx, &f.view);
    assert!(
        shown.starts_with("Added over-d at 0:12.0.") && shown.contains("the slot of d"),
        "{shown}"
    );
    let script = Project::open(&f.dir).expect("project").script;
    assert_eq!(script.lines[3].end, Some(15.0), "d keeps its end");
    assert_eq!(script.lines[4].start, 12.0);
}

#[gpui_kit::test]
fn a_script_changed_on_disk_refuses_the_line_once_and_keeps_its_text(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.set_now(206.3);
    press(cx, f.window, &["w"]);
    type_text(cx, &f, "Mine.");
    tw::set_line_field(&f.dir, "c", Field::Text("Agent text.".to_owned()), None).expect("edit");
    let theirs = script_text(&f);
    press(cx, f.window, &["enter"]);
    assert_eq!(script_text(&f), theirs, "nothing is written");
    let shown = message(cx, &f.view);
    assert!(shown.contains("changed on disk"), "{shown}");
    // Enter again adds it to the script as it is now.
    press(cx, f.window, &["enter"]);
    let script = Project::open(&f.dir).expect("project").script;
    assert_eq!(script.lines[2].text, "Agent text.");
    assert_eq!(script.lines[4].text, "Mine.");

    // Unless the place was taken meanwhile.
    press(cx, f.window, &["up"]); // d
    play_film(cx, &f);
    f.media.set_now(207.3); // film 13.0
    press(cx, f.window, &["w"]);
    type_text(cx, &f, "Mine too.");
    let theirs = tw::NewLine {
        start: 13.0,
        text: "Theirs.".to_owned(),
        ..tw::NewLine::default()
    };
    tw::add_line(&f.dir, &theirs, None).expect("add");
    press(cx, f.window, &["enter", "enter"]);
    let shown = message(cx, &f.view);
    assert!(shown.contains("theirs already starts at 0:13.0"), "{shown}");
    assert!(!script_text(&f).contains("Mine too."));
}

#[gpui_kit::test]
fn an_empty_script_is_watched_and_written_in_the_window(cx: &mut TestAppContext) {
    let f = open_with(cx, &[(DEVICE, 48_000)], empty_script);
    frame(cx, f.window);
    let blocked = f
        .view
        .read_with(cx, |view, _| view.blocked().map(str::to_owned))
        .expect("nothing to record yet");
    assert!(
        blocked.contains("Press F") && blocked.contains("W where"),
        "{blocked}"
    );
    // Every key that needs a line says so or does nothing.
    for key in [
        "space",
        "shift-space",
        "r",
        "enter",
        "shift-enter",
        "p",
        "shift-p",
        "s",
        "m",
        "shift-m",
        "e",
        "n",
        "up",
        "down",
        "left",
        "right",
    ] {
        press(cx, f.window, &[key]);
        frame(cx, f.window);
    }
    press(cx, f.window, &["n"]);
    assert!(message(cx, &f.view).contains("Press F"));

    // The film plays from its start, and goes on from where F left it.
    play_film(cx, &f);
    assert!(close(last_play(&f).0, 0.0));
    f.media.set_now(203.3);
    press(cx, f.window, &["f"]);
    assert!(close(film_now(cx, &f), 3.0));
    play_film(cx, &f);
    assert!(close(last_play(&f).0, 3.0));
    f.media.set_now(201.3);
    press(cx, f.window, &["w"]);
    assert_eq!(new_line_at(cx, &f), Some(4.0));
    type_text(cx, &f, "The first line.");
    press(cx, f.window, &["enter"]);
    assert_eq!(
        script_text(&f),
        "# Takewise script: one [[line]] table per line to speak.\n\n\
         [[line]]\nid = \"the-first-line\"\nstart = 4.0\ntext = \"The first line.\"\n"
    );
    assert_eq!(current_line(cx, &f).as_deref(), Some("the-first-line"));
    // It can be recorded at once.
    assert_eq!(
        f.view
            .read_with(cx, |view, _| view.blocked().map(str::to_owned)),
        None
    );
    record_take(cx, &f);
    assert_eq!(recorded(&f.dir)[0].0, "the-first-line");
}

#[gpui_kit::test]
fn an_empty_script_plays_from_the_start_after_the_films_end(cx: &mut TestAppContext) {
    let f = open_with(cx, &[(DEVICE, 48_000)], empty_script);
    // Without F, W writes at the film's start.
    press(cx, f.window, &["w"]);
    assert_eq!(new_line_at(cx, &f), Some(0.0));
    press(cx, f.window, &["escape"]);
    play_film(cx, &f);
    f.media.set_now(210.3);
    press(cx, f.window, &["f"]);
    play_film(cx, &f);
    assert!(close(last_play(&f).0, 10.0));
    f.media.set_now(210.4);
    frame(cx, f.window);
    assert!(!playing(cx, &f));
    assert!(close(film_now(cx, &f), 0.0), "{}", film_now(cx, &f));
}

#[gpui_kit::test]
fn m_sets_the_start_while_f_plays(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.set_now(203.55); // film 9.25
    press(cx, f.window, &["m"]);
    assert_eq!(start_of(&f.dir, "d"), 9.25);
    assert!(playing(cx, &f), "the film goes on");
}

#[gpui_kit::test]
fn f_stops_a_take_played_in_context_and_leaves_the_film(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    record_take(cx, &f);
    f.media.set_now(200.0);
    press(cx, f.window, &["p"]);
    frame(cx, f.window);
    f.media.set_now(203.3);
    press(cx, f.window, &["f"]);
    assert!(!playing(cx, &f));
    assert!(close(film_now(cx, &f), 9.0), "{}", film_now(cx, &f));
    // P goes back to the line.
    press(cx, f.window, &["p"]);
    frame(cx, f.window);
    assert!(close(last_play(&f).0, 6.0));
    press(cx, f.window, &["p"]);
    assert!(close(film_now(cx, &f), 6.0), "{}", film_now(cx, &f));
}

#[gpui_kit::test]
fn a_failed_take_does_not_stop_the_film_by_itself(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    // The player of a take heard before failed since.
    f.media.0.borrow_mut().take_failed = Some("gone".to_owned());
    play_film(cx, &f);
    f.media.set_now(203.3);
    frame(cx, f.window);
    assert!(playing(cx, &f));
}

#[gpui_kit::test]
fn f_and_w_are_letters_while_a_text_is_edited_and_off_in_the_setup_check(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    press(cx, f.window, &["e", "f", "w"]);
    f.view.read_with(cx, |view, _| {
        assert!(!view.recorder.is_playing());
        assert_eq!(view.new_line_at(), None, "still d's text");
        assert!(view.editing.is_some());
    });
    press(cx, f.window, &["escape", "c"]);
    assert!(f.view.read_with(cx, |view, _| view.setup.is_some()));
    press(cx, f.window, &["f", "w"]);
    frame(cx, f.window);
    assert!(!playing(cx, &f));
    assert!(f.view.read_with(cx, |view, _| view.editing.is_none()));
    let hints = f.view.read_with(cx, |view, _| view.key_hints());
    assert!(
        hints.contains("F play the film") && hints.contains("W write a line"),
        "{hints}"
    );
}

fn end_of(f: &Fixture, id: &str) -> Option<f64> {
    let script = Project::open(&f.dir).expect("project").script;
    script.lines[script.position(id).expect("line")].end
}

#[gpui_kit::test]
fn shift_m_ends_the_line_where_the_film_is(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.set_now(205.5128);
    press(cx, f.window, &["shift-m"]);
    assert_eq!(end_of(&f, "d"), Some(11.213), "to the millisecond");
    assert_eq!(start_of(&f.dir, "d"), 8.0, "the start stays");
    assert_eq!(message(cx, &f.view), "Saved d: end 11.213 s.");
    assert!(playing(cx, &f), "the film plays on");
    // Pressed again later, it moves the end.
    f.media.set_now(206.3);
    press(cx, f.window, &["shift-m"]);
    assert_eq!(end_of(&f, "d"), Some(12.0));
    // W then starts the next line there.
    press(cx, f.window, &["space", "w"]);
    assert_eq!(new_line_at(cx, &f), Some(12.0));
}

#[gpui_kit::test]
fn shift_m_needs_the_film_playing(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    press(cx, f.window, &["shift-m"]);
    let shown = message(cx, &f.view);
    assert!(
        shown.starts_with("⇧M sets the line's end while the film plays"),
        "{shown}"
    );
    // F left the film there, but it does not play.
    play_film(cx, &f);
    f.media.set_now(206.3);
    press(cx, f.window, &["f", "shift-m"]);
    assert_eq!(script_text(&f), SCRIPT);
}

#[gpui_kit::test]
fn shift_m_refuses_an_end_before_the_start(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    // In the pre-roll, and on the start itself to the millisecond.
    for now in [201.3, 202.3003] {
        f.media.set_now(now);
        press(cx, f.window, &["shift-m"]);
        let shown = message(cx, &f.view);
        assert!(
            shown.starts_with("Not saved: d starts at 0:08.0, and its end must come after"),
            "{shown}"
        );
        assert_eq!(script_text(&f), SCRIPT);
    }
}

#[gpui_kit::test]
fn shift_m_past_the_next_start_is_saved_and_said(cx: &mut TestAppContext) {
    let f = open(cx, &[(DEVICE, 48_000)]);
    press(cx, f.window, &["down"]); // b: 1.0, c starts at 1.5
    play_film(cx, &f);
    f.media.set_now(201.8); // film 1.5: up to c, no overlap
    press(cx, f.window, &["shift-m"]);
    assert_eq!(message(cx, &f.view), "Saved b: end 1.500 s.");
    f.media.set_now(202.3); // film 2.0
    press(cx, f.window, &["shift-m"]);
    assert_eq!(end_of(&f, "b"), Some(2.0));
    let shown = message(cx, &f.view);
    assert!(
        shown.starts_with("Saved b: end 2.000 s. Its slot overlaps the slot of c;"),
        "{shown}"
    );
    assert_eq!(start_of(&f.dir, "c"), 1.5, "c is not changed");
    assert_eq!(end_of(&f, "c"), None);
}

#[gpui_kit::test]
fn shift_m_is_refused_when_the_script_changed_on_disk(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.set_now(206.3);
    tw::set_line_field(&f.dir, "c", Field::Text("Agent text.".to_owned()), None).expect("edit");
    let theirs = script_text(&f);
    press(cx, f.window, &["shift-m"]);
    assert_eq!(script_text(&f), theirs, "nothing is written");
    let shown = message(cx, &f.view);
    assert!(shown.contains("changed on disk"), "{shown}");
    // The window reloaded, so it works now, beside the other edit.
    press(cx, f.window, &["shift-m"]);
    assert_eq!(end_of(&f, "d"), Some(12.0));
    assert!(script_text(&f).contains("Agent text."));
}

#[gpui_kit::test]
fn shift_m_during_a_take_leaves_the_take_running(cx: &mut TestAppContext) {
    let f = on_d(cx, |dir| {
        tw::set_line_field(dir, "d", Field::End(Some(14.0)), None).expect("end");
    });
    begin(cx, &f, 100.0);
    let zero = {
        let now = 104.0;
        f.media.set_now(now);
        now - film_now(cx, &f)
    };
    f.media.set_now(zero + 10.0);
    press(cx, f.window, &["shift-m"]);
    assert_eq!(end_of(&f, "d"), Some(10.0));
    // Past the new end and its tail, the take goes on to the end it
    // started with.
    f.media.set_now(zero + 13.0);
    frame(cx, f.window);
    f.view.read_with(cx, |view, _| {
        assert!(view.recorder.is_recording());
        let reading = view.prompter_line().expect("the line being read");
        assert_eq!(reading.end, 14.0, "the pace stays as well");
    });
    press(cx, f.window, &["space"]);
    assert_eq!(recorded(&f.dir).len(), 1);
}

#[gpui_kit::test]
fn shift_m_works_while_a_take_is_played(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    record_take(cx, &f);
    f.media.set_now(200.0);
    press(cx, f.window, &["p"]);
    frame(cx, f.window);
    f.media.set_now(203.3); // film 9.0
    press(cx, f.window, &["shift-m"]);
    assert_eq!(end_of(&f, "d"), Some(9.0));
}

#[gpui_kit::test]
fn w_names_shift_m_only_for_an_open_last_line(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    press(cx, f.window, &["up"]); // c: 1.5, d starts at 8.0
    play_film(cx, &f);
    f.media.set_now(205.3); // film 5.0
    press(cx, f.window, &["w"]);
    type_text(cx, &f, "In between.");
    press(cx, f.window, &["enter"]);
    assert_eq!(message(cx, &f.view), "Added in-between at 0:05.0.");
}

#[gpui_kit::test]
fn a_playback_that_cannot_start_keeps_the_place_f_left(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    record_take(cx, &f);
    play_film(cx, &f);
    f.media.set_now(205.3); // film 11.0
    press(cx, f.window, &["f"]);
    f.media.0.borrow_mut().take_open_error = Some("the take cannot be read".to_owned());
    press(cx, f.window, &["p"]);
    assert_eq!(message(cx, &f.view), "the take cannot be read");
    assert!(close(film_now(cx, &f), 11.0), "{}", film_now(cx, &f));
    press(cx, f.window, &["w"]);
    assert_eq!(new_line_at(cx, &f), Some(11.0));
}

#[gpui_kit::test]
fn a_film_that_has_not_started_yet_gives_its_real_place(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.0.borrow_mut().timebase = Some(Timebase {
        rate: 0.0,
        film_anchor_s: 6.0,
        host_anchor_s: 200.3,
    });
    // Past its scheduled start and before the window gives up on it.
    f.media.set_now(201.0);
    frame(cx, f.window);
    assert!(playing(cx, &f));
    assert!(close(film_now(cx, &f), 6.0), "{}", film_now(cx, &f));
    press(cx, f.window, &["w"]);
    assert_eq!(new_line_at(cx, &f), Some(6.0));
}

#[gpui_kit::test]
fn no_time_is_written_from_a_film_the_project_replaced(cx: &mut TestAppContext) {
    let f = on_d(cx, |_| {});
    play_film(cx, &f);
    f.media.set_now(206.3);
    let render = f.dir.join("film-v2.mp4");
    fs::write(&render, b"").expect("film");
    let info = FilmInfo {
        duration_s: 21.0,
        size: 0,
        modified: "2026-11-26T00:00:00Z".to_owned(),
    };
    // The keys read the project themselves; nothing reloaded it yet.
    tw::set_film(&f.dir, &render, &info, jiff::Timestamp::now()).expect("set film");
    for (keys, name) in [("shift-m", "⇧M"), ("m", "M"), ("w", "W")] {
        press(cx, f.window, &[keys]);
        let shown = message(cx, &f.view);
        assert!(
            shown.starts_with(&format!(
                "{name} is off: the project now uses another render"
            )),
            "{shown}"
        );
        assert_eq!(new_line_at(cx, &f), None);
        assert_eq!(script_text(&f), SCRIPT);
    }
}

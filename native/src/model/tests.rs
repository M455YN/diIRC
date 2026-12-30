use super::*;
use crate::bookmarks::Bookmark;
use crate::servers::Names;

/// History in a fresh temporary folder, removed at the end of the test.
struct Dir(std::path::PathBuf);

impl Dir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("luna-model-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        Self(std::env::temp_dir().join(name))
    }

    fn history(&self) -> History {
        History::new(self.0.join("old"), self.0.clone())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn model(dir: &Dir, lines: &[&str]) -> Model {
    let mut model = Model::new("me", "test", dir.history());
    for line in lines {
        model.receive(format!("{line}\r\n").parse().unwrap());
    }
    model
}

const JOINED: [&str; 2] = [":me!u@h JOIN #Chan", ":srv.test 353 me = #chan :me @+alice!a@h bob"];

#[test]
fn joining_opens_the_channel_with_its_members() {
    let dir = Dir::new();
    let model = model(&dir, &JOINED);
    assert_eq!(model.active, "#chan");
    assert_eq!(model.buffers["#chan"].name, "#Chan");
    assert_eq!(model.buffers["#chan"].members["alice"], ("@+".into(), "alice".into()));
    assert_eq!(model.buffers["#chan"].members.len(), 3);
}

#[test]
fn messages_land_in_the_right_buffer_and_count_as_unread() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    model.open(SERVER);
    for line in [":alice!a@h PRIVMSG #chan :hi ME: \u{2}bold\u{3}4,1red", ":alice!a@h PRIVMSG me :psst", ":srv.test NOTICE * :looking up"] {
        model.receive(format!("{line}\r\n").parse().unwrap());
    }
    let chan = &model.buffers["#chan"];
    assert_eq!((chan.unread, chan.mentioned), (1, true));
    assert_eq!(chan.lines.back().unwrap().text, "hi ME: boldred");
    assert_eq!(model.buffers["alice"].lines[0].text, "psst");
    assert_eq!(model.buffers[SERVER].lines[0].text, "looking up");
}

#[test]
fn the_open_channel_of_a_hidden_server_collects_unread_messages() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    model.visible = false;
    model.receive(":alice!a@h PRIVMSG #chan :hi\r\n".parse().unwrap());
    assert_eq!(model.buffers["#chan"].unread, 1);
}

#[test]
fn members_follow_nick_mode_quit_and_part() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    for line in [":alice!a@h NICK al", ":srv.test MODE #chan -o+v al bob", ":bob!b@h QUIT :bye"] {
        model.receive(format!("{line}\r\n").parse().unwrap());
    }
    let members = &model.buffers["#chan"].members;
    assert_eq!(members["al"].0, "+");
    assert!(!members.contains_key("alice") && !members.contains_key("bob"));
    assert_eq!(model.buffers["#chan"].lines.back().unwrap().text, "bob has quit (bye)");
    model.receive(":me!u@h PART #chan\r\n".parse().unwrap());
    assert!(!model.buffers.contains_key("#chan"));
    assert_eq!(model.active, SERVER);
}

#[test]
fn rejoining_keeps_the_open_channel_and_refreshes_members() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    model.open("bob");
    model.receive(":me!u@h JOIN #chan\r\n".parse().unwrap());
    assert_eq!(model.active, "bob");
    assert_eq!(model.buffers["#chan"].members.len(), 1);
}

#[test]
fn the_divider_marks_lines_that_came_while_away() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    model.open(SERVER);
    for line in [":bob!b@h JOIN #chan", ":bob!b@h PRIVMSG #chan :one", ":bob!b@h PART #chan"] {
        model.receive(format!("{line}\r\n").parse().unwrap());
    }
    model.open("#chan");
    assert_eq!((model.buffers["#chan"].unread, model.buffers["#chan"].fresh), (0, 2));
    model.open(SERVER);
    assert_eq!(model.buffers["#chan"].fresh, 0);
}

#[test]
fn only_messages_of_others_that_are_not_being_read_notify() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    let alert = |model: &mut Model, line: &str| {
        model.receive(line.parse().unwrap());
        model.alert.take().map(|alert| (alert.chat, alert.sender, alert.mention))
    };
    assert_eq!(alert(&mut model, ":bob!u@h PRIVMSG #chan :hi me\r\n"), None, "on screen");
    assert_eq!(alert(&mut model, ":bob!u@h PRIVMSG me :psst\r\n"), Some(("bob".into(), "bob".into(), false)));
    model.visible = false;
    assert_eq!(alert(&mut model, ":bob!u@h PRIVMSG #chan :hi me\r\n"), Some(("#Chan".into(), "bob".into(), true)));
    assert_eq!(alert(&mut model, ":me!u@h PRIVMSG #chan :from my phone\r\n"), None);
    assert_eq!(alert(&mut model, ":eve!u@h JOIN #chan\r\n"), None);
    assert_eq!(alert(&mut model, ":srv NOTICE me :hello\r\n"), None);
}

#[test]
fn people_have_other_names_once_the_server_tells() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    model.asks_about("#Chan");
    let lines = model.buffers[SERVER].lines.len();
    receive(&mut model, ":srv.test 352 me #chan ~ally host srv alice H@ :0 Alice Kowalska");
    receive(&mut model, ":srv.test 315 me #chan :End of /WHO list");
    assert_eq!(model.buffers[SERVER].lines.len(), lines, "asked by the app");
    let names =
        |model: &Model, nick| [Names::Nick, Names::RealName, Names::Username].map(|names| model.display_name(nick, names).to_string());
    assert_eq!(names(&model, "Alice"), ["Alice", "Alice Kowalska", "ally"]);
    assert_eq!(names(&model, "bob"), ["bob"; 3]);
    receive(&mut model, ":alice!~ally@h NICK :al");
    assert_eq!(names(&model, "al")[1], "Alice Kowalska");
    receive(&mut model, ":al!~ally@h QUIT :bye");
    receive(&mut model, ":al!eve@h JOIN #chan * :Eve");
    assert_eq!(names(&model, "al"), ["al", "Eve", "eve"], "someone else with that nick");
    receive(&mut model, ":srv.test 352 me #other u h srv x H :0 X");
    assert_eq!(model.buffers[SERVER].lines.len(), lines + 1, "asked by the user");
}

#[test]
fn the_message_of_the_day_is_kept_and_old_bouncers_tell_the_time() {
    let dir = Dir::new();
    let mut model = model(&dir, &[":s 375 me :- s -", ":s 372 me :- \u{2}Hello", ":s 372 me :-   art", ":s 376 me :End"]);
    assert_eq!(model.motd, ["Hello", "  art"]);

    let last = |model: &mut Model, text: &str| {
        model.receive(format!(":al!u@h PRIVMSG #c :{text}\r\n").parse().unwrap());
        let line = model.buffers["#c"].lines.back().unwrap();
        (line.time[11..].to_string(), line.text.clone())
    };
    assert_eq!(last(&mut model, "[00:00:01] hi").1, "[00:00:01] hi");
    model.znc_times = true;
    assert_eq!(last(&mut model, "[00:00:01] hi"), ("00:00:01".into(), "hi".into()));
    assert_eq!(last(&mut model, "[25:00] no").1, "[25:00] no");
    assert_eq!(last(&mut model, "[ok] no").1, "[ok] no");
}

#[test]
fn mentions_are_whole_words() {
    assert_eq!(split_mentions("hej Me, to me.", "me", &[]), [(false, "hej "), (true, "Me,"), (false, " to "), (true, "me"), (false, ".")]);
    assert_eq!(split_mentions("some mean żmeż", "me", &[]), [(false, "some mean żmeż")]);
    assert!(split_mentions("", "me", &["".into()]).is_empty());
}

#[test]
fn chosen_words_are_marked_too() {
    let split = |text| {
        split_mentions(text, "me", &["Wdrożenie".into(), "build failed".into()])
            .into_iter()
            .filter(|part| part.0)
            .map(|part| part.1)
            .collect::<Vec<_>>()
    };
    assert_eq!(split("WDROŻENIE: a build Failed, me: ok"), ["WDROŻENIE", "build Failed", "me:"]);
    assert!(split("wdrożenie_2 rebuild failed build failedx").is_empty());
}

#[test]
fn lists_change_what_is_already_shown_and_ignored_people_stay_quiet() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    model.open(SERVER);
    let say = |model: &mut Model, text: &str| {
        model.receive(format!(":alice!a@bad.net PRIVMSG #chan :{text}\r\n").parse().unwrap());
        (model.alert.take().is_some(), model.buffers["#chan"].unread)
    };
    assert_eq!(say(&mut model, "deploy"), (true, 1));
    model.set_lists(&["deploy".into()], &["@bad.net".into()]);
    let line = model.buffers["#chan"].lines.back().unwrap();
    assert!(line.mention && line.ignored);
    assert_eq!(say(&mut model, "hi me"), (false, 1));
    let lines = model.buffers[SERVER].lines.len();
    model.receive(":alice!a@bad.net NOTICE me :psst\r\n".parse().unwrap());
    assert_eq!(model.buffers[SERVER].lines.len(), lines);
    assert_eq!(model.nicks_like("a"), Vec::<String>::new(), "only in a conversation");
    model.open("#chan");
    assert!(model.nicks_like("a").is_empty() && model.nicks_like("B") == ["bob"]);
    model.set_lists(&[], &[]);
    assert_eq!(model.nicks_like("a"), ["alice"]);
    assert!(!model.buffers["#chan"].lines.back().unwrap().ignored);
}

#[test]
fn private_conversations_follow_the_chosen_order() {
    let dir = Dir::new();
    let mut model = model(&dir, &[]);
    for name in ["cyd", "ala", "bob"] {
        model.open(name);
    }
    model.open(SERVER);
    for (time, nick) in [("10", "bob"), ("11", "cyd")] {
        model.receive(format!("@time=2026-01-02T{time}:00:00.000Z :{nick}!u@h PRIVMSG me :hi\r\n").parse().unwrap());
    }
    model.open("cyd");
    let order =
        |alphabetical, recent, unread| model.private(alphabetical, recent, unread).iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>();
    assert_eq!(order(false, false, false), ["cyd", "ala", "bob"]);
    assert_eq!(order(true, false, false), ["ala", "bob", "cyd"]);
    assert_eq!(order(true, true, false), ["cyd", "bob", "ala"]);
    assert_eq!(order(true, true, true), ["bob", "cyd", "ala"]);
}

#[test]
fn deleted_messages_leave_a_note_and_no_trace_in_the_history() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    let hear = |model: &mut Model, line: &str| model.receive(format!("{line}\r\n").parse().unwrap());
    hear(&mut model, ":srv CAP * ACK :message-tags echo-message");
    model.open("#chan");
    model.sent("#chan", "zażółć sekret");
    hear(&mut model, "@msgid=a1 :me!u@h PRIVMSG #chan :zażółć sekret");
    hear(&mut model, "@msgid=b2 :alice!a@h PRIVMSG #chan :zostaje");
    hear(&mut model, "@msgid=c3 :alice!a@h PRIVMSG me :prywatnie");
    let number = |model: &Model, id: &str| {
        model.buffers["#chan"].first + model.buffers["#chan"].lines.iter().position(|line| line.id.as_deref() == Some(id)).unwrap() as i64
    };
    assert_eq!(model.deletable(number(&model, "a1")), None, "the server cannot do it");
    hear(&mut model, ":srv CAP * ACK :draft/message-redaction");
    assert_eq!((model.deletable(number(&model, "a1")), model.deletable(number(&model, "b2"))), (Some("a1"), None));
    hear(&mut model, ":srv FAIL REDACT REDACT_FORBIDDEN #chan a1 :Too old");
    assert!(model.buffers["#chan"].lines.back().unwrap().text.ends_with(": Too old"));

    let before = model.history.load("#chan", 100).unwrap().len();
    hear(&mut model, ":me!u@h REDACT #chan a1");
    hear(&mut model, ":alice!a@h REDACT me c3 :pomyłka");
    hear(&mut model, ":alice!a@h REDACT #chan unknown");
    let line = model.buffers["#chan"].line(number(&model, "a1")).unwrap();
    assert!(line.deleted && !line.text.contains("sekret"));
    assert_eq!(model.deletable(number(&model, "a1")), None);
    assert!(model.buffers["alice"].lines.back().unwrap().deleted);
    let kept = model.history.load("#chan", 100).unwrap();
    assert_eq!(kept.len(), before - 1);
    assert!(kept.iter().any(|entry| entry.text == "zostaje") && !kept.iter().any(|entry| entry.text.contains("sekret")));
    assert!(model.history.load("alice", 100).unwrap().is_empty());
    // The file goes on as before, and a bouncer does not bring the message back.
    hear(&mut model, "@msgid=d4 :alice!a@h PRIVMSG #chan :dalej");
    hear(&mut model, "@msgid=a1;time=2026-01-02T10:00:00.000Z :me!u@h PRIVMSG #chan :zażółć sekret");
    let kept = model.history.load("#chan", 100).unwrap();
    assert_eq!((kept.len(), kept.last().unwrap().text.as_str()), (before, "dalej"));
    assert!(model.history_error.is_none());
}

#[test]
fn signs_of_writing_come_and_go() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    let typing = |model: &mut Model, line: &str| {
        model.receive(format!("{line}\r\n").parse().unwrap());
        model.buffers["#chan"].typing().map(String::from).collect::<Vec<_>>()
    };
    assert!(!model.has_tags);
    typing(&mut model, ":srv CAP * ACK :message-tags");
    assert!(model.has_tags);
    assert_eq!(typing(&mut model, "@+typing=active :alice!a@h TAGMSG #chan"), ["alice"]);
    assert_eq!(typing(&mut model, "@+typing=active :bob!a@h TAGMSG #Chan"), ["alice", "bob"]);
    assert_eq!(typing(&mut model, "@+typing=done :alice!a@h TAGMSG #chan"), ["bob"]);
    assert_eq!(typing(&mut model, ":bob!a@h PRIVMSG #chan :hi"), Vec::<String>::new());
    assert_eq!(typing(&mut model, "@+typing=active :me!a@h TAGMSG #chan"), Vec::<String>::new());
    typing(&mut model, "@+typing=active :eve!a@h TAGMSG me");
    assert!(!model.buffers.contains_key("eve"));
}

#[test]
fn replies_find_their_message_also_after_a_restart() {
    let dir = Dir::new();
    let lines = [
        ":me!u@h JOIN #chan",
        ":srv CAP * ACK :message-tags echo-message",
        "@msgid=a1 :ala!u@h PRIVMSG #chan :**raz**  dwa",
        "@msgid=b1;+draft/reply=a1 :bob!u@h PRIVMSG #chan :ala: trzy",
        ":bob!u@h PRIVMSG #chan :ala: <\u{1d}\u{3}14**raz** d\u{f}> << cztery",
        "@msgid=b2;+reply=gone :bob!u@h PRIVMSG #chan :ala: pięć",
    ];
    let mut model = model(&dir, &lines);
    model.open("#chan");
    // Ours goes out with a quote and comes back with an id, here from a channel without colours.
    let answer = model.answer(1).unwrap();
    assert_eq!(answer, Reply { id: Some("a1".into()), nick: "ala".into(), preview: "**raz** dwa".into() });
    model.replied("#chan", "ala: <\u{1d}\u{3}14raz\u{f}> << sześć", "sześć", Some(answer));
    model.receive("@msgid=m1 :me!u@h PRIVMSG #chan :ala: <raz> << sześć\r\n".parse().unwrap());
    // From another client of the same bouncer.
    model.receive("@msgid=m2 :me!u@h PRIVMSG #chan :siedem\r\n".parse().unwrap());
    model.alert = None;
    model.visible = false;
    model.receive("@+draft/reply=m1 :bob!u@h PRIVMSG #chan :osiem\r\n".parse().unwrap());
    assert!(model.alert.take().is_some_and(|alert| alert.mention), "an answer to us is a mention");

    let check = |model: &Model| {
        let buffer = &model.buffers["#chan"];
        let found = |text: &str| {
            let index = buffer.lines.iter().position(|line| line.text == text).expect(text);
            let answered = model.answered(buffer.first + index as i64);
            answered.map(|number| buffer.lines[(number - buffer.first) as usize].text.as_str())
        };
        assert_eq!(found("trzy"), Some("**raz**  dwa"));
        assert_eq!(found("cztery"), Some("**raz**  dwa"));
        assert_eq!(found("ala: pięć"), None);
        assert_eq!(found("sześć"), Some("**raz**  dwa"));
        assert_eq!(found("osiem"), Some("sześć"));
        let texts = buffer.lines.iter().filter(|line| line.nick.is_some()).count();
        assert_eq!(texts, 7, "nothing is shown twice: {:?}", buffer.lines);
    };
    check(&model);
    let mut again = self::model(&dir, &[]);
    again.open("#chan");
    check(&again);
}

fn receive(model: &mut Model, line: &str) {
    model.receive(format!("{line}\r\n").parse().unwrap());
}

#[test]
fn a_refreshed_list_replaces_the_old_one_once_it_is_complete() {
    let dir = Dir::new();
    let mut model = model(&dir, &[":me!u@h JOIN #chan", ":srv 353 me = #chan :me @ala bob", ":srv 366 me #chan :End"]);
    assert!(model.asks_names() && !model.asks_names(), "not twice in a row");
    receive(&mut model, ":srv 353 me = #chan :me ala");
    assert_eq!(model.buffers["#chan"].members.len(), 3, "the old list stays until the end");
    receive(&mut model, ":srv 353 me = #chan :+ola");
    receive(&mut model, ":srv 366 me #chan :End");
    let members: Vec<_> = model.buffers["#chan"].members.values().map(|(prefix, nick)| format!("{prefix}{nick}")).collect();
    assert_eq!((members.join(" "), model.buffers["#chan"].listing.is_none()), ("ala me +ola".into(), true));
    model.open(SERVER);
    assert!(!model.asks_names(), "only channels have a list");
}

#[test]
fn the_card_of_a_person_knows_where_they_are_and_whether_they_are_away() {
    let dir = Dir::new();
    let mut model = model(&dir, &[":me!u@h JOIN #chan", ":srv 353 me = #chan :me @ala"]);
    assert_eq!((model.address("ala"), model.away("ala")), (None, None));
    assert!(model.needs_check("Ala") && !model.needs_check("ala"), "asked once");
    model.asks_about("Ala");
    let lines = model.buffers[SERVER].lines.len();
    for line in [":srv 352 me #chan ~al host.pl srv Ala G@ :0 Ala K", ":srv 315 me Ala :End of WHO"] {
        receive(&mut model, line);
    }
    assert_eq!(model.buffers[SERVER].lines.len(), lines, "the user did not ask");
    assert_eq!((model.address("ala"), model.away("ala")), (Some("~al@host.pl"), Some("")));
    receive(&mut model, ":ala!~al@host.pl AWAY :obiad");
    receive(&mut model, ":ala!~al@host.pl NICK :ola");
    assert_eq!((model.away("ala"), model.away("Ola")), (None, Some("obiad")));
    receive(&mut model, ":ola!~al@host.pl AWAY");
    assert_eq!(model.away("ola"), None);
    receive(&mut model, ":srv 306 me :You are away");
    assert_eq!(model.away("me"), Some(""));
}

#[test]
fn a_whois_is_collected_and_only_the_one_that_was_asked_for() {
    let dir = Dir::new();
    let mut model = model(&dir, &[]);
    assert!(model.asks_whois("ala"));
    let lines = model.buffer(SERVER).lines.len();
    for line in [
        "311 me Ala al host.pl * :Ala K",
        "312 me Ala srv :Opis",
        "330 me Ala alicja :is logged in as",
        "671 me Ala :TLS",
        "301 me Ala :obiad",
        "317 me Ala 65 1700000000 :idle",
    ] {
        receive(&mut model, &format!(":srv {line}"));
    }
    assert!(!model.whois.as_ref().unwrap().done);
    receive(&mut model, ":srv 318 me Ala :End");
    let whois = model.whois.as_ref().unwrap();
    let facts: Vec<_> = whois.facts.iter().map(|(_, value)| value.as_str()).collect();
    assert_eq!(facts, ["al@host.pl", "Ala K", "srv (Opis)", "alicja", "TLS", "obiad", "65", "1700000000"]);
    assert!(whois.done && !model.asks_whois("ALA"), "the last answer is still good");
    assert_eq!((model.buffer(SERVER).lines.len(), model.away("ala")), (lines, Some("obiad")));
    receive(&mut model, ":srv 311 me bob b h * :Bob");
    assert_eq!(model.buffer(SERVER).lines.len(), lines + 1, "typed by the user");
    assert!(model.asks_whois("nikt"));
    receive(&mut model, ":srv 401 me nikt :No such nick");
    receive(&mut model, ":srv 318 me nikt :End");
    assert!(model.whois.as_ref().is_some_and(|whois| whois.done && whois.facts.is_empty()));
    assert_eq!(model.buffer(SERVER).lines.len(), lines + 1);
}

#[test]
fn people_are_invited_only_where_we_can_and_have_to() {
    let dir = Dir::new();
    let mut lines = Vec::new();
    for (channel, prefix) in [("#a", "@"), ("#b", ""), ("#c", "%"), ("#d", "@")] {
        lines.push(format!(":me!u@h JOIN {channel}"));
        lines.push(format!(":srv 353 me = {channel} :{prefix}me ala"));
    }
    let mut model = model(&dir, &lines.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(model.ask_modes(), ["#a", "#c", "#d"]);
    assert!(model.ask_modes().is_empty(), "asked once");
    let count = model.buffer(SERVER).lines.len();
    receive(&mut model, ":srv 324 me #a +nit");
    receive(&mut model, ":srv 324 me #c +nt");
    assert_eq!(model.buffer(SERVER).lines.len(), count);
    receive(&mut model, ":ala!a@h MODE #d +i");
    assert_eq!(model.invite_channels().collect::<Vec<_>>(), ["#a", "#d"]);
    receive(&mut model, ":ala!a@h MODE #d -i");
    assert_eq!(model.invite_channels().collect::<Vec<_>>(), ["#a"]);
}

#[test]
fn what_we_write_to_ourselves_is_shown_once() {
    for caps in ["server-time", "echo-message"] {
        let dir = Dir::new();
        let mut model = model(&dir, &[&format!(":srv CAP * ACK :{caps}")]);
        model.open("me");
        model.sent("me", "notatka");
        receive(&mut model, "@msgid=a :me!u@h PRIVMSG me :notatka");
        if caps == "echo-message" {
            receive(&mut model, "@msgid=a :me!u@h PRIVMSG me :notatka");
        }
        assert_eq!(model.buffers["me"].lines.len(), 1);
        assert!(model.pending.is_empty());
    }
}

#[test]
fn passwords_for_services_do_not_come_back_into_the_history() {
    let dir = Dir::new();
    let mut model = model(&dir, &[":srv CAP * ACK :echo-message"]);
    model.sent_quietly(&Command::PRIVMSG("NickServ".into(), "IDENTIFY tajne".into()));
    model.sent_quietly(&Command::Raw("NOTICE".into(), vec!["x".into(), "tajne".into()]));
    for line in [":me!u@h PRIVMSG NickServ :IDENTIFY tajne", ":me!u@h NOTICE x :tajne"] {
        model.receive(format!("{line}\r\n").parse().unwrap());
    }
    assert_eq!(model.buffers.len(), 1);
    assert!(model.pending.is_empty());
}

#[test]
fn long_messages_split_without_breaking_characters() {
    assert_eq!(split_message("aaa bbb ccc", 7), ["aaa", "bbb ccc"]);
    assert_eq!(split_message("żółć", 3), ["ż", "ó", "ł", "ć"]);
    assert_eq!(split_message("short", 400), ["short"]);
}

#[test]
fn a_bookmark_finds_its_message_however_old_it_is() {
    let dir = Dir::new();
    let old = |n: i32| Entry {
        time: format!("2025-{:02}-{:02} {:02}:{:02}:00", n / 40320 + 1, n / 1440 % 28 + 1, n / 60 % 24, n % 60),
        sender: "bob".into(),
        text: format!("old {n}"),
        ..Entry::default()
    };
    let history = dir.history();
    for n in 0..3000 {
        history.append("#chan", &old(n), false).unwrap();
    }
    let mark = |n| Bookmark::new("s", "#chan", &Line::new(old(n))).unwrap();
    let mut model = model(&dir, &JOINED);
    let text = |model: &Model, number: i64| model.buffers["#chan"].line(number).unwrap().text.clone();
    let gaps = |model: &Model| model.buffers["#chan"].lines.iter().filter(|line| line.is_gap()).count();
    // Already loaded, then far away, near the beginning and close enough to load everything between.
    for (n, gap) in [(2990, 0), (1000, 1), (10, 1), (1000, 1), (2200, 0), (0, 1)] {
        let number = model.reveal(&mark(n)).unwrap();
        assert_eq!((text(&model, number), gaps(&model)), (format!("old {n}"), gap), "{n}");
        let lines = &model.buffers["#chan"].lines;
        assert!(lines.iter().any(|line| line.text == "old 2999") && lines.len() < 1100, "{n}: {}", lines.len());
        assert!(lines.iter().filter(|line| !line.is_gap()).is_sorted_by_key(|line| &line.time));
    }
    let lost = Bookmark { text: "gone".into(), ..mark(5) };
    assert_eq!(model.reveal(&lost), None);

    // Older messages load above the found one, which keeps its number.
    let number = model.reveal(&mark(1000)).unwrap();
    model.show_older();
    assert_eq!((text(&model, number), gaps(&model)), ("old 1000".into(), 1));
    assert_eq!(model.buffers["#chan"].lines[0].text, "old 650");

    // New messages push out the part above the gap, and the gap itself does no harm then.
    for n in 0..500 {
        model.receive(format!(":bob!b@h PRIVMSG #chan :new {n}\r\n").parse().unwrap());
        if model.buffers["#chan"].lines[0].is_gap() {
            break;
        }
    }
    assert!(model.buffers["#chan"].lines[0].is_gap());
    model.show_older();
    assert_eq!(gaps(&model), 0);
}

#[test]
fn history_survives_a_restart_and_older_lines_load_on_demand() {
    let dir = Dir::new();
    let mut first = model(&dir, &JOINED);
    for i in 0..PAGE + 50 {
        first.sent("#chan", &i.to_string());
    }
    assert_eq!(first.buffers["#chan"].lines.len(), PAGE);
    first.sent("#chan", "\u{1}ACTION waves\u{1}");
    first.note("#chan", "not saved".into());

    let mut second = Model::new("me", "test", dir.history());
    second.open("#Chan");
    let chan = &second.buffers["#chan"];
    assert_eq!(chan.lines.len(), PAGE);
    let last = chan.lines.back().unwrap();
    assert_eq!((last.text.as_str(), last.action, chan.unread), ("waves", true, 0));
    second.show_older();
    assert_eq!(second.buffers["#chan"].lines[1].text, "0");
    second.open(SERVER);
    assert_eq!(second.buffers["#chan"].lines.len(), PAGE);
}

/// Connects a model to a server that keeps the history, as if it had been away since `lines`.
fn returned(dir: &Dir) -> Model {
    let mut model = model(dir, &JOINED);
    receive(&mut model, "@time=2026-01-02T10:00:00.000Z;msgid=a1 :alice!a@h PRIVMSG #chan :before");
    model.connecting();
    for line in [
        ":s CAP * ACK :draft/chathistory draft/read-marker message-tags",
        ":s 005 me MONITOR=100 CHATHISTORY=2 :are supported",
        "@time=2026-01-02T11:00:00.000Z :s 422 me :no motd",
        "@time=2026-01-02T11:00:01.000Z :me!m@h JOIN #chan",
    ] {
        receive(&mut model, line);
    }
    model
}

fn asked(model: &mut Model) -> Vec<String> {
    model.requests.drain(..).map(|command| String::from(&command)).collect()
}

fn texts(model: &Model, chat: &str) -> Vec<String> {
    model.buffers[chat].lines.iter().filter(|line| line.nick.is_some()).map(|line| line.text.clone()).collect()
}

#[test]
fn missed_messages_come_in_order_and_in_pages() {
    let dir = Dir::new();
    let mut model = returned(&dir);
    model.visible = false;
    assert_eq!(asked(&mut model), ["CHATHISTORY TARGETS timestamp=2026-01-02T10:00:00.000Z timestamp=2026-01-02T11:00:00.000Z 2"]);
    receive(&mut model, ":s 366 me #chan :end");
    assert_eq!(asked(&mut model), ["CHATHISTORY BETWEEN #chan timestamp=2026-01-02T10:00:00.000Z timestamp=2026-01-02T11:00:01.000Z 2"]);
    receive(&mut model, "@time=2026-01-02T11:00:02.000Z :alice!a@h PRIVMSG #chan :live");
    assert_eq!(texts(&model, "#chan"), ["before"], "it waits for the older ones");
    for line in [
        ":s BATCH +1 chathistory #chan",
        "@batch=1;time=2026-01-02T10:00:00.000Z;msgid=a1 :alice!a@h PRIVMSG #chan :before",
        "@batch=1;time=2026-01-02T10:10:00.500Z;msgid=a2 :alice!a@h PRIVMSG #chan :one",
        ":s BATCH -1",
    ] {
        receive(&mut model, line);
    }
    assert_eq!(asked(&mut model), ["CHATHISTORY BETWEEN #chan timestamp=2026-01-02T10:10:00.499Z timestamp=2026-01-02T11:00:01.000Z 2"]);
    for line in [":s BATCH +2 chathistory #chan", "@batch=2;time=2026-01-02T10:20:00.000Z :me!m@h PRIVMSG #chan :two", ":s BATCH -2"] {
        receive(&mut model, line);
    }
    assert_eq!(texts(&model, "#chan"), ["before", "one", "two", "live"]);
    assert!(asked(&mut model).is_empty());
    assert_eq!(model.buffers["#chan"].unread, 2, "ours does not count");
}

#[test]
fn nothing_waits_for_a_history_that_does_not_come() {
    let dir = Dir::new();
    for end in [":s FAIL CHATHISTORY INVALID_TARGET BETWEEN #chan :no", ""] {
        let mut model = returned(&dir);
        receive(&mut model, ":s 366 me #chan :end");
        receive(&mut model, "@time=2026-01-02T11:00:02.000Z :alice!a@h PRIVMSG #chan :live");
        if end.is_empty() {
            model.release()
        } else {
            receive(&mut model, end)
        }
        assert_eq!(texts(&model, "#chan").last().unwrap(), "live");
    }
}

#[test]
fn private_messages_from_the_time_away_open_their_chat_but_services_do_not() {
    let dir = Dir::new();
    let mut model = returned(&dir);
    asked(&mut model);
    receive(&mut model, ":s CHATHISTORY TARGETS Bob 2026-01-02T10:30:00.000Z");
    receive(&mut model, ":s CHATHISTORY TARGETS NickServ 2026-01-02T10:30:00.000Z");
    receive(&mut model, ":s CHATHISTORY TARGETS #chan 2026-01-02T10:30:00.000Z");
    let sent = asked(&mut model);
    assert_eq!(sent[..2], ["MARKREAD Bob", "MONITOR + Bob"]);
    assert!(sent.len() == 3 && sent[2].starts_with("CHATHISTORY BETWEEN Bob timestamp=2026-01-02T10:00:00.000Z "), "{sent:?}");
    receive(&mut model, ":s 731 me :bob");
    assert_eq!(model.is_present("Bob"), Some(false));
    receive(&mut model, ":s 730 me :Bob!b@h");
    assert_eq!((model.is_present("bob"), model.is_present("ala")), (Some(true), None));
}

#[test]
fn what_was_read_elsewhere_is_not_new_and_reading_is_told() {
    let dir = Dir::new();
    let mut model = returned(&dir);
    model.release();
    model.visible = false;
    receive(&mut model, "@time=2026-01-02T12:00:00.200Z :alice!a@h PRIVMSG #chan :me: one");
    receive(&mut model, "@time=2026-01-02T12:00:05.000Z :alice!a@h PRIVMSG #chan :two");
    let unread = model.buffers["#chan"].unread;
    receive(&mut model, ":s MARKREAD #chan timestamp=2026-01-02T12:00:00.200Z");
    assert_eq!((unread > 1, model.buffers["#chan"].unread), (true, 1));
    receive(&mut model, ":s MARKREAD #chan *");
    receive(&mut model, ":s MARKREAD #chan timestamp=2026-01-02T12:00:05.000Z");
    assert_eq!((model.buffers["#chan"].unread, model.buffers["#chan"].mentioned), (0, false));
    asked(&mut model);
    model.visible = true;
    model.mark_read(true);
    assert!(asked(&mut model).is_empty(), "known already");
    receive(&mut model, "@time=2026-01-02T12:00:09.000Z :alice!a@h PRIVMSG #chan :three");
    model.mark_read(true);
    model.mark_read(true);
    assert_eq!(asked(&mut model), ["MARKREAD #Chan timestamp=2026-01-02T12:00:09.999Z"]);
}

#[test]
fn new_hosts_names_invitations_and_errors_are_told() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    receive(&mut model, ":alice!a@h CHGHOST ~al new.host");
    receive(&mut model, ":alice!al@new.host SETNAME :Alicja K");
    assert_eq!((model.address("alice"), model.display_name("alice", Names::RealName)), (Some("al@new.host"), "Alicja K"));
    for (line, part) in [(":alice!a@h INVITE me #secret", "/join #secret"), (":s FAIL JOIN X #a :Not today", "JOIN: Not today")] {
        receive(&mut model, line);
        assert!(model.buffers[&model.active].lines.back().unwrap().text.contains(part), "{part}");
    }
}

#[test]
fn replayed_messages_are_not_repeated() {
    let dir = Dir::new();
    let mut model = model(&dir, &JOINED);
    for text in ["old", "old", "newer"] {
        let line = format!("@time=2026-01-02T10:00:00.000Z :alice!a@h PRIVMSG #chan :{text}\r\n");
        model.receive(line.parse().unwrap());
    }
    let texts: Vec<_> = model.buffers["#chan"].lines.iter().filter(|l| l.nick.is_some()).map(|l| &l.text).collect();
    assert_eq!(texts, ["old", "newer"]);
}

use super::*;
use crate::Screen;

/// A screen of `cols` by six rows that keeps a thousand rows of history.
fn screen(cols: u16) -> Screen {
    Screen::new(cols, 6, 1000)
}

fn fed(cols: u16, bytes: &[u8]) -> Screen {
    let mut screen = screen(cols);
    screen.feed(bytes);
    screen
}

/// Everything up to and including the cursor's row.
fn snapshot_with(screen: &Screen, keeper: &mut Keeper) -> Vec<u8> {
    let grid = screen.term.grid();
    let of = Stamp {
        terminal: 0,
        epoch: 0,
        hidden: false,
    };
    keeper.read_again();
    look(grid, of, &Cut::ThroughCursor, 0, usize::MAX, keeper);
    keeper.lines().collect::<Vec<_>>().concat()
}

/// [`snapshot_with`], no block resolved.
fn snapshot(screen: &Screen) -> Vec<u8> {
    snapshot_with(screen, &mut Keeper::default())
}

fn grid(screen: &Screen) -> &Grid<Cell> {
    screen.term.grid()
}

/// The saved anchor of every cell of `line`, as `(number, role)`.
fn keys(screen: &Screen, line: i32) -> Vec<Option<(u32, Stripe)>> {
    (0..grid(screen).columns())
        .map(|col| {
            let link = grid(screen)[Line(line)][Column(col)].hyperlink()?;
            let number = link.uri().strip_prefix(SAVED_ANCHOR)?.split_once('.')?.0;
            Some((number.parse().ok()?, Stripe::of_saved(link.uri())?))
        })
        .collect()
}

/// Every cell from the top of the history to the last non-empty row, as the fields the kept
/// screen promises to keep.
fn cells(screen: &Screen) -> Vec<Vec<String>> {
    let grid = grid(screen);
    let mut rows: Vec<Vec<String>> = (grid.topmost_line().0..=grid.bottommost_line().0)
        .map(|line| {
            let row = &grid[Line(line)];
            (0..grid.columns())
                .map(|col| {
                    let cell = &row[Column(col)];
                    let link = cell.hyperlink().map(|link| link.uri().to_owned());
                    assert!(
                        link.as_deref()
                            .is_none_or(|uri| uri.starts_with(SAVED_ANCHOR)),
                        "a link survived: {link:?}"
                    );
                    format!(
                        "{:?}{:?}|{:?}|{:?}|{:?}|{:?}|{link:?}",
                        cell.c,
                        cell.zerowidth().unwrap_or_default(),
                        cell.fg,
                        cell.bg,
                        cell.underline_color(),
                        cell.flags,
                    )
                })
                .collect()
        })
        .collect();
    let blank = format!(
        "{:?}{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        ' ',
        <&[char]>::default(),
        Pen::DEFAULT.fg,
        Pen::DEFAULT.bg,
        None::<Color>,
        Flags::empty(),
        None::<String>,
    );
    while rows
        .last()
        .is_some_and(|row| row.iter().all(|cell| *cell == blank))
    {
        rows.pop();
    }
    rows
}

/// Feeds `bytes`, keeps them, replays into a fresh screen of `replay_cols` and returns both.
fn round_trip(cols: u16, replay_cols: u16, bytes: &[u8]) -> (Screen, Screen, Vec<u8>) {
    let original = fed(cols, bytes);
    let snap = snapshot(&original);
    let replayed = fed(replay_cols, &snap);
    (original, replayed, snap)
}

/// The text of the screen with its history, the rows that wrap joined, lines by `|`.
fn rewrapped(screen: &Screen) -> String {
    let grid = grid(screen);
    let mut lines = Vec::new();
    let mut line = String::new();
    for row in grid.topmost_line().0..=grid.bottommost_line().0 {
        let row = &grid[Line(row)];
        line.extend(
            (0..grid.columns())
                .filter(|&c| {
                    !row[Column(c)]
                        .flags
                        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                })
                .map(|c| row[Column(c)].c),
        );
        if !row[Column(grid.columns() - 1)]
            .flags
            .contains(Flags::WRAPLINE)
        {
            lines.push(std::mem::take(&mut line).trim_end().to_owned());
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("|")
}

#[test]
fn colours_and_styles_come_back_cell_for_cell() {
    let bytes = "\x1b[31mred\x1b[0m \x1b[38;5;1mindexed\x1b[0m \
                 \x1b[38;2;10;20;30mrgb\x1b[0m \x1b[44mbg\x1b[0m\r\n\
                 \x1b[1mbold\x1b[2mdim\x1b[22mx \x1b[3mitalic\x1b[23m \
                 \x1b[7minverse\x1b[27m \x1b[8mhidden\x1b[28m \x1b[9mstrike\x1b[29m\r\n\
                 \x1b[4mu\x1b[4:2md\x1b[4:3mc\x1b[4:4mo\x1b[4:5ma\x1b[24m \
                 \x1b[4:3;58;2;200;100;0mcurl\x1b[59mplain\x1b[58;5;9mpal\x1b[0m\r\n\
                 \x1b[95;104mbright\x1b[39;49m end\r\n";
    let (original, replayed, _) = round_trip(80, 80, bytes.as_bytes());
    assert_eq!(cells(&replayed), cells(&original));
}

#[test]
fn a_placeholder_cell_comes_back_with_its_marks_and_the_colours_that_name_the_image() {
    // The foreground is the image's id and the underline the placement's, so both are part
    // of the cell's text.
    let bytes = "\x1b[38;5;42m\x1b[58;2;1;2;3m\u{10EEEE}\u{305}\u{30D}\u{10EEEE}\u{305}\u{30E}\
                 \x1b[0m\r\n\x1b[38;2;0;1;2m\u{10EEEE}\u{30D}\x1b[0m\r\n";
    let (original, replayed, _) = round_trip(20, 20, bytes.as_bytes());
    assert_eq!(cells(&replayed), cells(&original));
    let cell = &grid(&replayed)[Line(0)][Column(1)];
    assert_eq!(cell.c, '\u{10EEEE}');
    assert_eq!(cell.zerowidth(), Some(&['\u{305}', '\u{30E}'][..]));
    assert_eq!(cell.fg, Color::Indexed(42));
    assert!(cell.underline_color().is_some());
}

#[test]
fn a_named_colour_stays_apart_from_its_palette_slot() {
    let (_, replayed, _) = round_trip(20, 20, b"\x1b[31ma\x1b[38;5;1mb\r\n");
    let row = &grid(&replayed)[Line(0)];
    assert_eq!(row[Column(0)].fg, Color::Named(NamedColor::Red));
    assert_eq!(row[Column(1)].fg, Color::Indexed(1));
}

#[test]
fn an_unchanged_pen_writes_no_sgr() {
    let (_, _, snap) = round_trip(40, 40, b"\x1b[31mone two three\x1b[0m\r\n");
    assert_eq!(snap, b"\x1b[31mone two three\x1b[0m\r\n");
}

#[test]
fn wide_characters_and_emoji_clusters_come_back() {
    let bytes = "漢字 a👍🏽b 🇹🇷 ❤️ é\r\n".as_bytes();
    let (original, replayed, _) = round_trip(20, 20, bytes);
    assert_eq!(cells(&replayed), cells(&original));
    let row = &grid(&replayed)[Line(0)];
    assert!(row[Column(0)].flags.contains(Flags::WIDE_CHAR));
    assert!(row[Column(1)].flags.contains(Flags::WIDE_CHAR_SPACER));
}

#[test]
fn a_wrapped_row_rewraps_at_the_new_width() {
    let long = format!("{}\r\nnext\r\n", "abcdefghij".repeat(3));
    // Narrow → wide: the three wrapped rows join into one.
    let (_, wide, snap) = round_trip(10, 40, long.as_bytes());
    assert!(!snap.windows(2).take(30).any(|w| w == b"\r\n"));
    let first: String = (0..30).map(|c| grid(&wide)[Line(0)][Column(c)].c).collect();
    assert_eq!(first, "abcdefghij".repeat(3));
    assert_eq!(grid(&wide)[Line(1)][Column(0)].c, 'n');
    // Wide → narrow: an unwrapped long row wraps again.
    let (_, narrow, _) = round_trip(40, 10, long.as_bytes());
    let grid = grid(&narrow);
    let text: String = (grid.topmost_line().0..=grid.bottommost_line().0)
        .flat_map(|line| (0..10).map(move |c| (line, c)))
        .map(|(line, c)| grid[Line(line)][Column(c)].c)
        .collect();
    assert!(text.starts_with(&"abcdefghij".repeat(3)), "{text}");
    assert!(
        grid[Line(grid.topmost_line().0)][Column(9)]
            .flags
            .contains(Flags::WRAPLINE)
    );
}

#[test]
fn a_wide_character_pushed_to_the_next_row_comes_back_whole() {
    // 9 columns of text, then a wide character that does not fit.
    let (original, replayed, _) = round_trip(10, 10, "123456789漢\r\n".as_bytes());
    assert_eq!(cells(&replayed), cells(&original));
}

#[test]
fn links_are_dropped_and_their_text_kept() {
    let bytes =
        b"\x1b]8;;bateri://block/3\x07$ ls\x1b]8;;\x07 \x1b]8;;https://x.dev\x07x\x1b]8;;\x07\r\n";
    let (_, replayed, snap) = round_trip(20, 20, bytes);
    assert!(!snap.windows(2).any(|w| w == b"\x1b]"));
    let text: String = (0..6)
        .map(|c| grid(&replayed)[Line(0)][Column(c)].c)
        .collect();
    assert_eq!(text, "$ ls x");
    // `cells` asserts there is no link left.
    cells(&replayed);
}

/// The roles of the block-anchor tests: 3 succeeded, 4 failed, 5 runs.
fn ledger() -> Keeper {
    let mut keeper = Keeper::default();
    keeper.learn(
        [
            &b"133;D;0;bt_block=3"[..],
            b"133;D;1;bt_block=4",
            b"133;A;bt_block=5",
        ]
        .into_iter(),
    );
    keeper
}

#[test]
fn a_finished_blocks_anchor_comes_back_saved_with_its_role() {
    let bytes = b"\x1b]8;;bateri://block/3\x07$ ls\x1b]8;;\x07\r\nout\r\n\
                  \x1b]8;;bateri://block/4\x07$ false\x1b]8;;\x07 \
                  \x1b]8;;https://x.dev\x07x\x1b]8;;\x07\r\n\
                  \x1b]8;;bateri://block/5\x07$ run\x1b]8;;\x07\r\n";
    let original = fed(40, bytes);
    let snap = snapshot_with(&original, &mut ledger());
    let text = String::from_utf8(snap.clone()).unwrap();
    assert!(
        text.starts_with("\x1b]8;;bateri://sblock/1.success\x07$ ls\x1b]8;;\x07\r\nout\r\n"),
        "{text:?}"
    );
    assert!(text.contains("\x1b]8;;bateri://sblock/2.error\x07$ false\x1b]8;;\x07 x\r\n"));
    // The running block and the foreign link leave only their text.
    assert!(
        !text.contains("block/5") && !text.contains("x.dev"),
        "{text:?}"
    );
    let replayed = fed(40, &snap);
    let success = Some((1, Stripe::Success));
    let error = Some((2, Stripe::Error));
    assert_eq!(
        keys(&replayed, 0)[..5],
        [success, success, success, success, None]
    );
    assert_eq!(keys(&replayed, 1)[0], None);
    let row = keys(&replayed, 2);
    assert!(row[..7].iter().all(|key| *key == error), "{row:?}");
    assert_eq!(row[7], None);
    assert!(keys(&replayed, 3).iter().all(Option::is_none));
    // The text and the pen are what they were.
    let text_of = |screen: &Screen| -> Vec<String> {
        (0..4)
            .map(|line| {
                (0..40)
                    .map(|col| {
                        let cell = &grid(screen)[Line(line)][Column(col)];
                        format!("{:?}{:?}{:?}", cell.c, cell.fg, cell.flags)
                    })
                    .collect()
            })
            .collect()
    };
    assert_eq!(text_of(&replayed), text_of(&original));
}

#[test]
fn a_multi_row_command_stays_one_saved_block() {
    // Every row of the command carries the same link: the wrapped row and the continuation
    // row after a line break alike, at the old and a new width.
    let bytes = b"\x1b]8;;bateri://block/3\x07$ abcdefghijkl\r\n> done\x1b]8;;\x07\r\n";
    let original = fed(10, bytes);
    let snap = snapshot_with(&original, &mut ledger());
    let success = Some((1, Stripe::Success));
    for width in [10, 40] {
        let replayed = fed(width, &snap);
        let rows = if width == 10 { 3 } else { 2 };
        for line in 0..rows {
            assert_eq!(
                keys(&replayed, line)[0],
                success,
                "width {width}, row {line}"
            );
        }
    }
}

#[test]
fn a_second_save_writes_the_same_bytes() {
    // A terminal kept, started again and kept once more: its anchors are already saved ones
    // and no mark knows them; the link carries the colour.
    let bytes = b"\x1b]8;;bateri://block/4\x07$ false\x1b]8;;\x07\r\nout\r\n\
                  \x1b]8;;bateri://block/3\x07$ ls\x1b]8;;\x07\r\n";
    let original = fed(40, bytes);
    let first = snapshot_with(&original, &mut ledger());
    let replayed = fed(40, &first);
    assert_eq!(snapshot_with(&replayed, &mut ledger()), first);
    assert_eq!(snapshot_with(&replayed, &mut Keeper::default()), first);
}

#[test]
fn trailing_empty_rows_are_dropped_and_the_stream_ends_with_a_line_break() {
    let (_, _, snap) = round_trip(20, 20, b"one\r\n\r\ntwo\r\n\r\n\r\n");
    assert_eq!(snap, b"one\r\n\r\ntwo\r\n");
    let (_, _, empty) = round_trip(20, 20, b"\r\n\r\n");
    assert!(empty.is_empty());
}

#[test]
fn a_coloured_blank_tail_is_kept_and_the_pen_is_reset_before_the_break() {
    let (original, replayed, snap) = round_trip(20, 20, b"a\x1b[41m   \x1b[0m\r\nb\r\n");
    assert_eq!(cells(&replayed), cells(&original));
    assert!(snap.starts_with(b"a\x1b[41m   \x1b[0m\r\nb"));
}

#[test]
fn history_above_the_screen_is_included() {
    let text: String = (0..20).map(|n| format!("line {n}\r\n")).collect();
    let (original, replayed, _) = round_trip(20, 20, text.as_bytes());
    assert!(grid(&original).history_size() > 0);
    assert_eq!(cells(&replayed), cells(&original));
}

#[test]
fn a_kept_screen_names_no_column_at_another_width() {
    // A wide character's wrap with its continuation erased, and a tab in a wrapping row's
    // last cell: wider and narrower, the next row survives and the text rewraps.
    for cols in [6, 14, 40] {
        let (_, replayed, _) = round_trip(10, cols, "abcdefghi漢\x1b[2K\r\nnext".as_bytes());
        assert_eq!(rewrapped(&replayed), "abcdefghi|next", "{cols} columns");
        let (_, replayed, _) = round_trip(10, cols, b"abcdefghi KL\x1b[1;10H\t\x1b[3;1Hz");
        assert_eq!(rewrapped(&replayed), "abcdefghi KL|z", "{cols} columns");
        let (_, replayed, _) = round_trip(10, cols, b"ab\tcd\r\nnext");
        assert_eq!(rewrapped(&replayed), "ab      cd|next", "{cols} columns");
    }
}

// Where the kept screen stops, over the whole of `Screen::kept_lines`.

/// What is kept of a screen of 40 columns fed `bytes`.
fn kept(bytes: &str) -> String {
    let screen = fed(40, bytes.as_bytes());
    let lines = screen.kept_lines(&mut Keeper::default());
    String::from_utf8(lines.concat()).expect("UTF-8")
}

#[test]
fn what_is_kept_stops_before_the_prompt_being_typed() {
    // Waiting: the prompt row and the half-typed line (wrapped onto a second row, the link
    // still open as zsh keeps it until the command starts) stay out.
    let history = kept(&format!(
        "out1\r\n\x1b]133;A;bt_block=1\x07\x1b]8;;bateri://block/1\x07$ \x1b]133;B\x07{}",
        "half".repeat(10)
    ));
    assert_eq!(history, "out1\r\n");
}

#[test]
fn what_is_kept_has_a_ctrl_l_copy_of_the_same_prompt() {
    // A redraw reprints the prompt with the same number; the copy pushed into the history is
    // history, only the live run is cut.
    let history = kept(
        "\x1b]133;A;bt_block=1\x07\x1b]8;;bateri://block/1\x07$ \x1b]133;B\x07ls\x1b]8;;\x07\r\nmid\r\n\
         \x1b]8;;bateri://block/1\x07$ \x1b]133;B\x07ty",
    );
    assert_eq!(history, "$ ls\r\nmid\r\n");
}

#[test]
fn what_is_kept_has_the_running_commands_last_row() {
    let history = kept(
        "\x1b]133;A;bt_block=1\x07\x1b]8;;bateri://block/1\x07$ ls\x1b]8;;\x07\r\n\
         \x1b]133;C\x07line1\r\npart",
    );
    assert_eq!(history, "$ ls\r\nline1\r\npart\r\n");
}

#[test]
fn without_marks_the_cursors_row_is_not_kept() {
    assert_eq!(kept("out\r\n$ "), "out\r\n");
}

#[test]
fn without_marks_the_whole_wrapped_prompt_line_is_not_kept() {
    // A half-typed command wrapped past the 40 columns; the rows wrapping into the
    // cursor's go with it.
    assert_eq!(kept(&format!("out\r\n$ {}", "half".repeat(12))), "out\r\n");
}

#[test]
fn a_prompt_that_names_no_block_is_not_kept_while_it_waits() {
    assert_eq!(
        kept("out\r\n\x1b]133;A\x07$ \x1b]133;B\x07secret"),
        "out\r\n"
    );
}

/// The blocks of a shell: the prompt of block `id`, then what its command did.
fn prompt(id: u32) -> String {
    format!(
        "\x1b]133;A;bt_block={id}\x07\x1b]8;;bateri://block/{id}\x07$ \x1b]8;;\x07\x1b]133;B\x07"
    )
}

fn ran(id: u32, code: i32, out: &str) -> String {
    format!("\x1b]133;C\x07\r\n{out}\r\n\x1b]133;D;{code};bt_block={id}\x07")
}

#[test]
fn what_is_kept_saves_a_finished_blocks_anchor_with_its_role() {
    let history = kept(&format!(
        "{}cmd1{}{}cmd2{}{}ready",
        prompt(1),
        ran(1, 0, "out1"),
        prompt(2),
        ran(2, 1, "out2"),
        prompt(3),
    ));
    assert_eq!(
        history,
        "\x1b]8;;bateri://sblock/1.success\x07$ \x1b]8;;\x07cmd1\r\nout1\r\n\
         \x1b]8;;bateri://sblock/2.error\x07$ \x1b]8;;\x07cmd2\r\nout2\r\n"
    );
}

#[test]
fn what_is_kept_reads_the_primary_screen_under_the_alternate_one() {
    assert_eq!(
        kept("primary\r\n\x1b]133;C\x07\x1b[?1049hALTSCREEN"),
        "primary\r\n"
    );
    // Without marks the cursor's row of the primary screen is the one left out.
    assert_eq!(kept("primary\r\n$ vi\x1b[?1049hALTSCREEN"), "primary\r\n");
}

#[test]
fn a_saved_block_keeps_its_number_when_the_lines_above_it_leave() {
    let mut screen = Screen::new(40, 4, 6);
    let mut keeper = Keeper::default();
    for id in 1..=2 {
        screen.feed(format!("{}c{id}{}", prompt(id), ran(id, 0, "out")).as_bytes());
    }
    screen.feed(b"\x1b]133;C\x07");
    let before = screen.kept_lines(&mut keeper);
    let second = before
        .iter()
        .find(|line| line.windows(2).any(|w| w == b"c2"))
        .expect("the second command")
        .clone();
    assert!(
        second.windows(9).any(|w| w == b"2.success"),
        "{:?}",
        String::from_utf8_lossy(&second)
    );
    // The first block leaves the history.
    screen.feed("more\r\n".repeat(5).as_bytes());
    let after = screen.kept_lines(&mut keeper);
    assert!(!after.iter().any(|line| line.windows(2).any(|w| w == b"c1")));
    assert!(
        after.contains(&second),
        "the line is byte for byte what it was"
    );
}

#[test]
fn a_full_history_is_kept_without_the_line_that_may_be_the_rest_of_one() {
    let mut screen = Screen::new(10, 3, 4);
    screen.feed(b"\x1b]133;C\x07");
    screen.feed(format!("{}\r\n", "abcdefghij".repeat(3)).as_bytes());
    screen.feed("x\r\n".repeat(4).as_bytes());
    let text = String::from_utf8(screen.kept_lines(&mut Keeper::default()).concat()).unwrap();
    assert!(!text.contains("abc") && !text.contains("hij"), "{text:?}");
    assert!(text.starts_with("x\r\n"), "{text:?}");
}

#[test]
fn a_forget_that_waits_for_the_primary_screen_keeps_no_history() {
    let mut screen = Screen::new(20, 3, 100);
    screen.feed(b"\x1b]133;C\x07");
    for n in 0..10 {
        screen.feed(format!("old {n}\r\n").as_bytes());
    }
    screen.feed(b"\x1b[?1049h");
    screen.forget_history();
    let text = String::from_utf8(screen.kept_lines(&mut Keeper::default()).concat()).unwrap();
    assert!(
        !text.contains("old 0") && !text.contains("old 5"),
        "{text:?}"
    );
}

#[test]
fn nothing_but_the_primary_screens_text_is_in_what_is_kept() {
    let mut screen = Screen::new(40, 6, 100);
    screen.feed(
        b"\x1b]0;TITLE-SECRET\x07\x1b]52;c;Q0xJUC1TRUNSRVQ=\x07\x1b_APC-SECRET\x1b\\\
          \x1b]7;file://host/PATH-SECRET\x07\x1b]133;C\x07shown\r\n\
          \x1b[?1049hALT-SECRET\x1b]0;unfinished",
    );
    let text = String::from_utf8(screen.kept_lines(&mut Keeper::default()).concat()).unwrap();
    assert_eq!(text, "shown\r\n");
}

// Looks that follow one another: each reads what came since the one before.

/// The lines of a look that reads every row again, knowing what `keeper` knows of blocks.
fn from_nothing(screen: &Screen, keeper: &Keeper, limit: usize) -> Vec<Vec<u8>> {
    let mut fresh = keeper.clone();
    fresh.read_again();
    screen.keep(&mut fresh, limit);
    fresh.lines().map(<[u8]>::to_vec).collect()
}

/// Brings `copy` to what `keeper` holds by what `change` says of it.
fn follow(copy: &mut Vec<Vec<u8>>, change: &Change, keeper: &Keeper) {
    let line = |at: usize| keeper.line(at).expect("a line").to_vec();
    if change.whole {
        *copy = keeper.lines().map(<[u8]>::to_vec).collect();
        return;
    }
    copy.drain(..change.front);
    copy.truncate(copy.len() - change.back);
    for &at in &change.patched {
        copy[at] = line(at);
    }
    copy.extend((keeper.len() - change.added..keeper.len()).map(line));
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        // xorshift64
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

/// What a program might write next, `block` being the shell's newest.
fn something(dice: &mut Dice, block: &mut u32) -> String {
    let text = |dice: &mut Dice| -> String {
        let words = [
            "a", "bb ", " ", "漢", "e\u{301}", "\x1b[31m", "\x1b[0m", "\x1b[44m",
        ];
        (0..dice.roll(30))
            .map(|_| words[dice.roll(words.len() as u64) as usize])
            .collect()
    };
    match dice.roll(20) {
        0..=4 => (0..1 + dice.roll(12))
            .map(|_| format!("{}\r\n", text(dice)))
            .collect(),
        5 => text(dice),
        6 => {
            *block += 1;
            format!(
                "\r\n\x1b]133;A;bt_block={block}\x07\x1b]8;;bateri://block/{block}\x07$ \x1b]133;B\x07{}",
                text(dice)
            )
        }
        7 => format!("\x1b]8;;\x07\x1b]133;C\x07\r\n{}\r\n", text(dice)),
        8 => format!("\x1b]133;D;{};bt_block={block}\x07", dice.roll(2)),
        9 => format!("\x1b[{}A\r\x1b[{}K", 1 + dice.roll(6), dice.roll(3)),
        10 => format!(
            "\x1b[{};{}H{}",
            1 + dice.roll(6),
            1 + dice.roll(20),
            text(dice)
        ),
        11 => format!("\x1b[{}J", [0, 1, 2, 2, 3][dice.roll(5) as usize]),
        12 => "\r\n".repeat(1 + dice.roll(10) as usize),
        13 => format!(
            "\x1b[?1049h{}\r\n{}{}",
            text(dice),
            text(dice),
            if dice.roll(3) == 0 { "" } else { "\x1b[?1049l" }
        ),
        14 => "\x1b[?1049l".to_owned(),
        15 => format!(
            "\x1b[{};{}r\x1b[{};1H\n\n{}\n\x1b[r",
            1 + dice.roll(3),
            4 + dice.roll(3),
            4 + dice.roll(3),
            text(dice)
        ),
        16 => "\x1b[2M\x1b[1L\x1bM".to_owned(),
        17 if dice.roll(8) == 0 => "\x1bc".to_owned(),
        _ => format!("{}\r\n", "long ".repeat(dice.roll(30) as usize)),
    }
}

#[test]
fn a_look_after_another_leaves_what_a_look_from_nothing_does() {
    for seed in 1..=120 {
        let mut dice = Dice(u64::wrapping_mul(seed, 0x9e37_79b9_7f4a_7c15));
        let history = [0, 3, 9, 40, 400][dice.roll(5) as usize];
        let mut screen = Screen::new(20, 6, history);
        let mut keeper = Keeper::default();
        let mut copy = Vec::new();
        let mut block = 0;
        for step in 0..150 {
            match dice.roll(24) {
                0 => screen.resize(10 + dice.roll(20) as u16, 3 + dice.roll(8) as u16),
                1 => screen.forget_history(),
                2 if dice.roll(3) == 0 => drop(screen.image()),
                3 if dice.roll(3) == 0 => {
                    // Lines from before what the terminal has; whoever follows takes all anew.
                    keeper.hold(vec![b"older\r\n".to_vec(); dice.roll(4) as usize]);
                    copy = keeper.lines().map(<[u8]>::to_vec).collect();
                }
                _ => screen.feed(something(&mut dice, &mut block).as_bytes()),
            }
            if dice.roll(3) == 0 {
                continue;
            }
            let change = screen.keep(&mut keeper, usize::MAX);
            follow(&mut copy, &change, &keeper);
            let lines: Vec<Vec<u8>> = keeper.lines().map(<[u8]>::to_vec).collect();
            let shown = |lines: &[Vec<u8>]| String::from_utf8_lossy(&lines.concat()).into_owned();
            assert_eq!(
                shown(&copy),
                shown(&lines),
                "seed {seed} step {step}: what the change told"
            );
            assert_eq!(
                shown(&lines),
                shown(&from_nothing(&screen, &keeper, usize::MAX)),
                "seed {seed} step {step}: history {history}"
            );
        }
    }
}

#[test]
fn under_a_limit_the_lines_are_the_newest_that_fit() {
    for seed in 1..=20 {
        let mut dice = Dice(u64::wrapping_mul(seed, 0x2545_f491_4f6c_dd1d));
        let mut screen = Screen::new(20, 6, 200);
        let mut keeper = Keeper::default();
        let mut copy = Vec::new();
        let mut block = 0;
        let limit = 4096;
        for step in 0..200 {
            screen.feed(something(&mut dice, &mut block).as_bytes());
            let change = screen.keep(&mut keeper, limit);
            follow(&mut copy, &change, &keeper);
            let lines: Vec<Vec<u8>> = keeper.lines().map(<[u8]>::to_vec).collect();
            assert_eq!(copy, lines, "seed {seed} step {step}");
            assert!(keeper.bytes() <= limit, "seed {seed} step {step}");
            let all = from_nothing(&screen, &keeper, usize::MAX);
            assert!(all.ends_with(&lines), "seed {seed} step {step}");
        }
    }
}

#[test]
fn a_look_reads_only_what_came_since_the_one_before() {
    for history in [1_000, 100_000] {
        let mut screen = Screen::new(80, 24, history);
        let mut keeper = Keeper::default();
        screen.feed(b"\x1b]133;C\x07");
        screen.feed("row\r\n".repeat(history + 100).as_bytes());
        screen.keep(&mut keeper, usize::MAX);
        assert!(keeper.rows_read() >= history, "{}", keeper.rows_read());
        screen.feed(b"one more\r\n");
        let change = screen.keep(&mut keeper, usize::MAX);
        // The screen, the row that left it, and the blank one the cursor is on.
        assert!(keeper.rows_read() <= 24 + 1, "{}", keeper.rows_read());
        assert_eq!(
            (change.whole, change.front, change.back, change.added),
            (false, 1, 0, 1)
        );
        screen.feed("more\r\n".repeat(300).as_bytes());
        screen.keep(&mut keeper, usize::MAX);
        assert!(keeper.rows_read() <= 24 + 300, "{}", keeper.rows_read());
        // Empty rows at the end are looked through once.
        screen.feed("\r\n".repeat(500).as_bytes());
        screen.keep(&mut keeper, usize::MAX);
        screen.feed(b"\r\n");
        screen.keep(&mut keeper, usize::MAX);
        assert!(keeper.rows_read() <= 24 + 2, "{}", keeper.rows_read());
    }
}

#[test]
fn a_block_that_ends_long_after_its_prompt_left_the_screen_changes_that_line_alone() {
    let mut screen = Screen::new(40, 6, 1000);
    let mut keeper = Keeper::default();
    screen.feed(format!("{}make\x1b]133;C\x07\r\n", prompt(1)).as_bytes());
    screen.feed("out\r\n".repeat(200).as_bytes());
    let change = screen.keep(&mut keeper, usize::MAX);
    assert!(change.whole);
    assert_eq!(keeper.line(0), Some(&b"$ make\r\n"[..]));
    screen.feed(b"\x1b]133;D;0;bt_block=1\x07");
    let change = screen.keep(&mut keeper, usize::MAX);
    assert_eq!(change.patched, [0]);
    assert_eq!((change.front, change.back, change.added), (0, 0, 0));
    assert!(keeper.rows_read() <= 6 + 1, "{}", keeper.rows_read());
    assert_eq!(
        keeper.line(0),
        Some(&b"\x1b]8;;bateri://sblock/1.success\x07$ \x1b]8;;\x07make\r\n"[..])
    );
}

#[test]
fn what_is_being_typed_is_never_kept_however_long_it_is() {
    let mut screen = Screen::new(80, 24, 10_000);
    let mut keeper = Keeper::default();
    // The link of a prompt stays open while its command is typed.
    screen.feed(
        b"out\r\n\x1b]133;A;bt_block=1\x07\x1b]8;;bateri://block/1\x07$ \x1b]133;B\x07cat <<END\r\n",
    );
    for typed in [5, 700, 3] {
        screen.feed("> secret\r\n".repeat(typed).as_bytes());
        screen.keep(&mut keeper, usize::MAX);
        let lines: Vec<&[u8]> = keeper.lines().collect();
        assert_eq!(lines, [&b"out\r\n"[..]]);
    }
}

#[test]
fn lines_from_before_stay_until_as_many_rows_follow_them() {
    let mut screen = Screen::new(20, 4, 20);
    let mut keeper = Keeper::default();
    keeper.hold(
        (0..10)
            .map(|n| format!("old {n}\r\n").into_bytes())
            .collect(),
    );
    let text = |screen: &Screen, keeper: &mut Keeper| {
        screen.keep(keeper, usize::MAX);
        String::from_utf8(keeper.lines().collect::<Vec<_>>().concat()).unwrap()
    };
    screen.feed("new\r\n".repeat(5).as_bytes());
    assert!(text(&screen, &mut keeper).starts_with("old 0\r\n"));
    screen.feed("new\r\n".repeat(12).as_bytes());
    let kept = text(&screen, &mut keeper);
    assert!(
        !kept.contains("old 0") && kept.contains("old 9"),
        "{kept:?}"
    );
    screen.feed("new\r\n".repeat(30).as_bytes());
    let kept = text(&screen, &mut keeper);
    assert!(!kept.contains("old"), "{kept:?}");
}

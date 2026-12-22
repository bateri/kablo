//! Round trips: a stream is fed to a [`Screen`], written as an image, the image is fed to
//! a blank screen of the same size, and the two agree on everything a `Term` shows and on
//! everything the writer probes. Every scene of the corpus is a test of its own.

use alacritty_terminal::grid::Cursor;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell as TermCell, Flags};
use alacritty_terminal::vte::ansi::{
    CharsetIndex, Color, CursorShape, CursorStyle, KeyboardModes, Rgb,
};
use kablo_proto::program_status::{MAX_TITLE, STATUS_PAYLOAD_LIMIT, State};

use super::*;
use crate::image::{LAST_SETTABLE_COLOR, MODES, MODES_NOT_WRITTEN, Pen, Probed, encode, live_link};
use crate::kept::Kept;
use crate::marks::{DIRECTORY_HOSTS, DOCK_LIMIT, MARK_LIMIT, PROMPT_BYTES};
use crate::tail::KEEP_LIMITS;

const HISTORY: usize = 1000;

fn screen(columns: u16, rows: u16) -> Screen {
    Screen::new(columns, rows, HISTORY)
}

fn fed(columns: u16, rows: u16, bytes: &[u8]) -> Screen {
    let mut screen = screen(columns, rows);
    screen.feed(bytes);
    screen
}

/// The writer's own output and what it probed; the screen is spent afterwards.
fn encoded(screen: &mut Screen) -> (Vec<u8>, Probed) {
    let heard = screen.heard.clone();
    encode(&mut screen.term, &move || heard.title())
}

/// What `Term` shows of the active screen without a probe.
fn readable(screen: &Screen) -> String {
    let term = &screen.term;
    let grid = term.grid();
    let cursor = |cursor: &Cursor<TermCell>| {
        format!(
            "{:?} wrap={} pen={:?} link={:?} sets={:?}",
            cursor.point,
            cursor.input_needs_wrap,
            Pen::of(&cursor.template),
            cursor.template.hyperlink().as_ref().map(live_link),
            cursor.charsets,
        )
    };
    // Only the colours the program changed.
    let colors: Vec<(usize, Rgb)> = (0..=LAST_SETTABLE_COLOR)
        .filter_map(|index| term.colors()[index].map(|rgb| (index, rgb)))
        .collect();
    format!(
        "mode={:?}\ncursor={}\nsaved={}\ncolors={colors:?}\nhistory={}\nstyle={:?}\ntitle={:?}",
        term.mode(),
        cursor(&grid.cursor),
        cursor(&grid.saved_cursor),
        grid.history_size(),
        term.cursor_style(),
        unset_is_empty(screen.title()),
    )
}

/// A title that was never set and an empty one: no sequence sets the first after the
/// second, and a window title reads the two alike (the writer's known limit).
fn unset_is_empty(title: Option<String>) -> Option<String> {
    title.filter(|title| !title.is_empty())
}

/// [`Probed`] with its titles read that way.
fn alike(mut probed: Probed) -> Probed {
    probed.title = unset_is_empty(probed.title);
    for entry in &mut probed.titles {
        *entry = unset_is_empty(entry.take());
    }
    probed
}

/// The canonical text of a blank cell on the default pen.
fn blank_cell() -> String {
    format!(
        "{:?}{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        ' ',
        <&[char]>::default(),
        Pen::DEFAULT.fg,
        Pen::DEFAULT.bg,
        None::<Color>,
        Flags::empty(),
        None::<String>,
    )
}

/// Every cell of the active screen, history included, as the fields an image promises to
/// keep. What it does not promise is left out: the second half of a wide character is the
/// character's (erasing under one leaves it without its spacer, and the image writes the
/// character whole); a wrap and the blank of a wide character that did not fit belong to a
/// row's last cell, elsewhere they are what a shift (`DCH`) left behind; and the blanks
/// that end a row, which a line break stands in for, are the default blank whatever pen
/// wrote them. Trailing blank rows are not told apart from missing ones.
fn cells(screen: &Screen) -> Vec<Vec<String>> {
    let grid = screen.term.grid();
    let invisible = |cell: &TermCell| {
        (cell.c == ' ' || cell.c == '\0')
            && cell.bg == Pen::DEFAULT.bg
            && !cell
                .flags
                .intersects(Flags::INVERSE | Flags::STRIKEOUT | Flags::ALL_UNDERLINES)
            && cell.zerowidth().is_none_or(<[char]>::is_empty)
    };
    // The cell a cursor waiting to wrap is written again, and that clears its wrap flag.
    let waiting: Vec<i32> = [&grid.cursor, &grid.saved_cursor]
        .into_iter()
        .filter(|cursor| cursor.input_needs_wrap)
        .map(|cursor| cursor.point.line.0)
        .collect();
    let mut rows: Vec<Vec<String>> = (grid.topmost_line().0..=grid.bottommost_line().0)
        .map(|line| {
            let row = &grid[Line(line)];
            let width = grid.columns();
            // A wrap means something where a row follows; on the screen's last row it
            // leads nowhere (the rows after it were scrolled away).
            let wraps = line < grid.bottommost_line().0 && !waiting.contains(&line);
            let ends = (0..width)
                .rposition(|col| !invisible(&row[Column(col)]))
                .map_or(0, |last| last + 1);
            (0..width)
                .map(|col| {
                    let cell = &row[Column(col)];
                    let first_half = col
                        .checked_sub(1)
                        .is_some_and(|before| row[Column(before)].flags.contains(Flags::WIDE_CHAR));
                    if first_half {
                        return "second half".to_owned();
                    }
                    // The blank at a row's end that a wide character left: what it shows
                    // is its background.
                    if wraps
                        && col + 1 == width
                        && cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
                    {
                        return format!("leading spacer|{:?}|{:?}", cell.bg, cell.flags);
                    }
                    if col >= ends
                        && !(wraps && col + 1 == width && cell.flags.contains(Flags::WRAPLINE))
                    {
                        return blank_cell();
                    }
                    let link = cell.hyperlink().map(|link| live_link(&link));
                    let flags = if wraps && col + 1 == width {
                        cell.flags
                    } else {
                        cell.flags - Flags::WRAPLINE - Flags::LEADING_WIDE_CHAR_SPACER
                    } - Flags::WIDE_CHAR_SPACER;
                    format!(
                        "{:?}{:?}|{:?}|{:?}|{:?}|{flags:?}|{link:?}",
                        cell.c,
                        cell.zerowidth().unwrap_or_default(),
                        cell.fg,
                        cell.bg,
                        cell.underline_color(),
                    )
                })
                .collect()
        })
        .collect();
    let blank = blank_cell();
    while rows
        .last()
        .is_some_and(|row| row.iter().all(|cell| *cell == blank))
    {
        rows.pop();
    }
    rows
}

/// Fails with the first cell that differs instead of both screens in full.
fn assert_same_cells(replayed: &[Vec<String>], original: &[Vec<String>], image: &[u8]) {
    for (row, (got, want)) in replayed.iter().zip(original).enumerate() {
        for (column, (got, want)) in got.iter().zip(want).enumerate() {
            assert_eq!(
                got,
                want,
                "row {row}, column {column}; the image: {:?}",
                lossy(image)
            );
        }
    }
    assert_eq!(replayed.len(), original.len(), "rows; {:?}", lossy(image));
}

/// Fails with the neighbourhood of the first byte that differs.
fn assert_same_bytes(got: &[u8], want: &[u8]) {
    let at = got
        .iter()
        .zip(want)
        .position(|(got, want)| got != want)
        .unwrap_or(got.len().min(want.len()));
    let around = |bytes: &[u8]| {
        lossy(
            bytes
                .get(at.saturating_sub(120)..(at + 60).min(bytes.len()))
                .unwrap_or_default(),
        )
    };
    assert!(
        got == want,
        "the bytes differ at {at}:\n got ...{:?}\nwant ...{:?}",
        around(got),
        around(want)
    );
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

struct Trip {
    probed: Probed,
    /// The title the blank screen ended up with.
    title: Option<String>,
}

/// Writes the image of a screen and checks it three ways: a blank screen of the same size
/// fed the image shows what the original showed (the active screen cell for cell, the
/// modes, cursors, palette, history and style); that screen's own image is the same bytes
/// (which compares every cell of **both** screens and every probed field); and
/// [`Screen::image`] — which leaves the screen live — gives the same bytes and a screen
/// that still shows the same.
fn trip_of(mut original: Screen) -> Trip {
    let (columns, rows) = original.size();
    let shown = readable(&original);
    let grid = cells(&original);

    let (first, probed) = encoded(&mut original);
    let mut replayed = fed(columns, rows, &first);
    assert_eq!(readable(&replayed), shown, "the image: {:?}", lossy(&first));
    assert_same_cells(&cells(&replayed), &grid, &first);
    let title = unset_is_empty(replayed.title());

    // `image` on a screen built from the image is the writer's output again (no open
    // sequence here), and the screen it leaves is the one it was.
    let mut live = fed(columns, rows, &first);
    let before = readable(&live);
    let cells_before = cells(&live);
    let image = live.image();
    assert_same_bytes(&image, &first);
    assert_eq!(readable(&live), before);
    assert_eq!(cells(&live), cells_before);

    let (second, again) = encoded(&mut replayed);
    assert_same_bytes(&second, &first);
    assert_eq!(alike(again), alike(probed.clone()));
    Trip { probed, title }
}

fn trip(columns: u16, rows: u16, bytes: &[u8]) -> Trip {
    trip_of(fed(columns, rows, bytes))
}

// ─── the corpus: one scene, one test ─────────────────────────────────────────────

#[test]
fn a_blank_screen_comes_back_blank() {
    let trip = trip(20, 6, b"");
    assert_eq!(trip.probed.tabs, [8, 16]);
    assert_eq!(trip.probed.region, (0, 5));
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
    trip(80, 6, bytes.as_bytes());
}

#[test]
fn a_named_colour_stays_apart_from_its_palette_slot() {
    let fg = |screen: &Screen, column: usize| screen.term.grid()[Line(0)][Column(column)].fg;
    let original = fed(20, 6, b"\x1b[31ma\x1b[38;5;1mb\r\n");
    assert_ne!(fg(&original, 0), fg(&original, 1));
    let mut blank = screen(20, 6);
    blank.feed(&fed(20, 6, b"\x1b[31ma\x1b[38;5;1mb").image());
    assert_ne!(fg(&blank, 0), fg(&blank, 1));
    trip_of(original);
}

#[test]
fn wide_characters_and_emoji_come_back() {
    trip(
        20,
        6,
        "漢字 a👍🏽b 🇹🇷 ❤️ é\r\n👨\u{200d}👩\u{200d}👧 x\u{0301}\r\n".as_bytes(),
    );
}

#[test]
fn a_wide_character_at_the_edge_wraps_and_comes_back() {
    trip(10, 6, "abcdefghi漢字\r\nnext".as_bytes());
}

#[test]
fn a_wrap_a_wide_character_made_keeps_its_rows_after_the_character_goes() {
    // A wide character that did not fit left its spacer and wrapped; the row it went to
    // is erased, or overwritten from its start.
    trip(10, 6, "abcdefghi漢\x1b[2K\r\nnext".as_bytes());
    trip(10, 6, "abcdefghi漢\r\x1b[K  x\r\nnext".as_bytes());
}

#[test]
fn a_long_line_wraps_across_rows_and_comes_back_wrapped() {
    let screen = fed(10, 6, "abcdefghij".repeat(3).as_bytes());
    let wrapped = |line: i32| {
        screen.term.grid()[Line(line)][Column(9)]
            .flags
            .contains(Flags::WRAPLINE)
    };
    assert!(wrapped(0) && wrapped(1));
    trip_of(screen);
}

#[test]
fn a_wrapped_row_keeps_its_erased_continuation() {
    // The first row wraps into the second, which is erased afterwards: the wrap flag
    // stays, the continuation is blank.
    trip(10, 6, b"abcdefghijXY\x1b[2K\r\nnext");
    trip(10, 4, b"one\r\ntwo\r\nabcdefghijXY\r\nz\r\nw\x1b[1J");
}

#[test]
fn scrollback_above_the_screen_comes_back() {
    let text: String = (0..40).map(|n| format!("line {n}\r\n")).collect();
    let original = fed(20, 6, text.as_bytes());
    assert!(original.term.grid().history_size() > 0);
    trip_of(original);
}

#[test]
fn a_scrolling_region_comes_back_with_the_text_inside_it() {
    let trip = trip(
        20,
        8,
        b"top\x1b[3;6r\x1b[3;1Hone\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\x1b[8;1Hbottom",
    );
    assert_eq!(trip.probed.region, (2, 5));
}

#[test]
fn origin_mode_keeps_the_cursor_inside_the_region() {
    let trip = trip(20, 8, b"\x1b[3;6r\x1b[?6h\x1b[2;4Hz");
    assert_eq!(trip.probed.region, (2, 5));
}

#[test]
fn a_vim_like_alternate_screen_comes_back_with_both_cursors_and_the_region() {
    let mut bytes: String = (0..12).map(|n| format!("line {n}\r\n")).collect();
    // The primary's saved cursor (bold green, line drawing in G0), then the shell's
    // prompt.
    bytes.push_str("\x1b[3;5H\x1b[1;32m\x1b(0\x1b7\x1b(B\x1b[0m\x1b[8;1H$ vim");
    // vim: the alternate screen, a region, a status line, its own saved cursor and a
    // cursor with an open link.
    bytes.push_str("\x1b[?1049h\x1b[2;7r\x1b[H~\r\n~\x1b[8;1H\x1b[7m-- INSERT --\x1b[0m");
    bytes.push_str("\x1b[4;3H\x1b[4mx\x1b7\x1b[24m\x1b[5;10H\x1b]8;id=a;https://x.dev\x07li");
    let original = fed(20, 8, bytes.as_bytes());
    assert!(original.term.mode().contains(TermMode::ALT_SCREEN));
    let trip = trip_of(original);
    assert_eq!(trip.probed.region, (1, 6));
}

#[test]
fn the_primary_screen_is_what_it_was_after_leaving_the_alternate_one() {
    let bytes = b"one\r\ntwo\x1b[1;2H\x1b7\x1b[2;3H\x1b[?1049hvim\x1b[?1049l";
    let original = fed(20, 6, bytes);
    assert!(!original.term.mode().contains(TermMode::ALT_SCREEN));
    trip_of(original);
}

#[test]
fn the_primary_saved_cursor_survives_the_alternate_screen() {
    // `?1049h` overwrote the saved cursor with the cursor (2;3): the replay must carry
    // that, not the `ESC 7` before it.
    let bytes = "one\r\ntwo\x1b[1;2H\x1b7\x1b[2;3H\x1b[?1049hvim\x1b[?1049l";
    let mut original = fed(20, 6, bytes.as_bytes());
    let (image, _) = encoded(&mut original);
    let replayed = fed(20, 6, &image);
    assert_eq!(
        replayed.term.grid().saved_cursor.point,
        alacritty_terminal::index::Point::new(Line(1), Column(2))
    );
    trip(20, 6, bytes.as_bytes());
}

#[test]
fn application_cursor_keys_keypad_and_paste_modes_come_back() {
    trip(20, 6, b"\x1b[?1h\x1b=\x1b[?2004h\x1b[?1004h\x1b[?1007h");
}

#[test]
fn mouse_modes_and_encodings_come_back() {
    trip(20, 6, b"\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h");
    trip(20, 6, b"\x1b[?1000h\x1b[?1005h");
    trip(20, 6, b"\x1b[?1003h\x1b[?1003l\x1b[?1002h");
}

#[test]
fn wrap_insert_newline_and_hidden_cursor_modes_come_back() {
    trip(20, 6, b"\x1b[?7l\x1b[4h\x1b[20h\x1b[?25l");
}

#[test]
fn every_cursor_shape_and_blinking_comes_back() {
    for (code, shape, blinking) in [
        (1, CursorShape::Block, true),
        (2, CursorShape::Block, false),
        (3, CursorShape::Underline, true),
        (4, CursorShape::Underline, false),
        (5, CursorShape::Beam, true),
        (6, CursorShape::Beam, false),
    ] {
        let trip = trip(20, 6, format!("\x1b[{code} q").as_bytes());
        assert_eq!(
            trip.probed.cursor_style,
            Some(CursorStyle { shape, blinking }),
            "DECSCUSR {code}"
        );
    }
}

#[test]
fn a_default_cursor_style_and_default_tabs_write_nothing() {
    let mut screen = fed(20, 6, b"$ ");
    let (bytes, probed) = encoded(&mut screen);
    assert_eq!(probed.cursor_style, None);
    assert_eq!(probed.tabs, [8, 16]);
    let text = lossy(&bytes);
    assert!(
        !text.contains(" q") && !text.contains("\x1b[3g"),
        "{text:?}"
    );
}

#[test]
fn modes_palette_style_keyboard_titles_tabs_and_the_active_set_come_back() {
    let bytes = "\x1b]4;1;rgb:12/34/56\x07\x1b]11;rgb:01/02/03\x07\x1b]12;#ff0000\x07\
                 \x1b[6 q\
                 \x1b[>1u\x1b[>3u\x1b[=5;1u\
                 \x1b]2;first\x07\x1b[22t\x1b]2;second\x07\x1b[22t\x1b]2;now\x07\
                 \x1b[3g\x1b[5G\x1bH\x1b[13G\x1bH\
                 \x1b)0\x0e\x1b[2;3Habc\
                 \x1b[?2004h\x1b[?1004h\x1b[?1002h\x1b[?1006h\x1b[?1h\x1b=\x1b[4h\x1b[?7l\x1b[20h\x1b[?25l";
    let trip = trip(20, 6, bytes.as_bytes());
    let probed = &trip.probed;
    assert_eq!(probed.tabs, [4, 12]);
    assert_eq!(probed.charset, CharsetIndex::G1);
    assert_eq!(
        probed.keyboard,
        [
            vec![
                KeyboardModes::DISAMBIGUATE_ESC_CODES,
                KeyboardModes::from_bits_truncate(3)
            ],
            Vec::new()
        ]
    );
    assert_eq!(
        probed.titles,
        [Some("first".to_owned()), Some("second".to_owned())]
    );
    assert_eq!(probed.title.as_deref(), Some("now"));
    assert_eq!(trip.title.as_deref(), Some("now"));
    assert_eq!(
        probed.cursor_style,
        Some(CursorStyle {
            shape: CursorShape::Beam,
            blinking: false
        })
    );
}

#[test]
fn the_palette_comes_back_changed_and_only_changed() {
    let bytes = b"\x1b]4;5;rgb:aa/bb/cc\x07\x1b]10;rgb:11/22/33\x07x";
    let mut original = fed(20, 6, bytes);
    let (image, _) = encoded(&mut original);
    let text = lossy(&image);
    assert_eq!(text.matches("\x1b]4;").count(), 1, "{text:?}");
    assert!(text.contains("\x1b]4;5;rgb:aa/bb/cc\x07"), "{text:?}");
    assert!(text.contains("\x1b]10;rgb:11/22/33\x07"), "{text:?}");
    trip(20, 6, bytes);
}

#[test]
fn the_keyboard_stack_kept_off_the_alternate_screen_comes_back() {
    // alacritty keeps the alternate stack when the screen is left and gives it back on
    // the next entry.
    let trip_off = trip(20, 6, b"\x1b[>1u\x1b[?1049h\x1b[>2u\x1b[>4u\x1b[?1049l");
    assert_eq!(
        trip_off.probed.keyboard,
        [
            vec![KeyboardModes::DISAMBIGUATE_ESC_CODES],
            vec![
                KeyboardModes::REPORT_EVENT_TYPES,
                KeyboardModes::REPORT_ALTERNATE_KEYS
            ]
        ]
    );
    // And on the alternate screen, its stack is the active one.
    let trip_on = trip(20, 6, b"\x1b[>1u\x1b[?1049h\x1b[>2u");
    assert_eq!(
        trip_on.probed.keyboard,
        [
            vec![KeyboardModes::DISAMBIGUATE_ESC_CODES],
            vec![KeyboardModes::REPORT_EVENT_TYPES]
        ]
    );
}

#[test]
fn links_with_their_ids_clusters_wide_characters_and_wrapped_rows_come_back() {
    let bytes = format!(
        "\x1b]8;;https://a.dev/3\x07$ ls\x1b]8;;\x07\r\n\
         \x1b]8;id=k;https://x.dev\x07x\x1b]8;;\x07 \x1b]8;;file:///tmp\x07t\x1b]8;;\x07\r\n\
         漢字 a👍🏽b 🇹🇷 ❤️ é\r\n{}\r\n\
         \x1b]8;;https://a.dev/4\x07$ typ",
        "abcdefghij".repeat(3)
    );
    trip(10, 6, bytes.as_bytes());
}

#[test]
fn a_tab_comes_back_in_its_cell_and_the_text_after_it_in_place() {
    // The stops in force when the row was written are not the replay's: the default
    // ones, then custom ones.
    trip(20, 6, b"\tx\tu\r\nab\tc");
    trip(20, 6, b"\x1b[3g\x1b[5G\x1bH\x1b[12G\x1bH\r\n\tT\tU\r\n\tx");
}

#[test]
fn a_wrapped_row_with_a_background_does_not_colour_the_rest_of_the_row() {
    // The continuation starts with a coloured cell and ends short; the screen scrolls for
    // the wrap, and the new row would come filled with that colour.
    let text: String = (0..8).map(|n| format!("row {n}\r\n")).collect();
    trip(
        10,
        4,
        format!("{text}\x1b[42mabcdefghijkl\x1b[0m\r\nz").as_bytes(),
    );
}

#[test]
fn a_tab_cell_keeps_the_background_it_had() {
    // A tab only turns a blank cell into a tab: the cell keeps its green.
    let original = fed(20, 6, b"\x1b[42m\x1b[K\x1b[0m\x1b[1G\tx");
    let first = original.term.grid()[Line(0)][Column(0)].clone();
    assert_eq!(first.c, '\t');
    assert_ne!(
        first.bg,
        Color::Named(alacritty_terminal::vte::ansi::NamedColor::Background)
    );
    trip_of(original);
}

#[test]
fn a_tab_in_a_wrapping_rows_last_cell_keeps_the_wrap() {
    trip(10, 6, b"abcdefghi KL\x1b[1;10H\t\x1b[3;1Hz");
}

#[test]
fn the_last_columns_tab_stop_comes_back() {
    // A stop set there, and a fresh grid's stop there cleared: a tab cannot tell either
    // at this width, a wider grid can.
    let trip_set = trip(12, 6, b"\x1b[3g\x1b[5G\x1bH\x1b[12G\x1bH");
    assert_eq!(
        (trip_set.probed.tabs, trip_set.probed.last_tab),
        (vec![4], true)
    );
    let trip_clear = trip(17, 6, b"\x1b[3g\x1b[5G\x1bH");
    assert_eq!(
        (trip_clear.probed.tabs, trip_clear.probed.last_tab),
        (vec![4], false)
    );
    // The defaults write nothing.
    assert!(trip(17, 6, b"x").probed.last_tab);
}

#[test]
fn the_line_drawing_set_and_its_cells_come_back() {
    trip(20, 6, b"\x1b(0lqqk\x1b(B ok\r\n\x1b(0x");
}

#[test]
fn a_cursor_waiting_to_wrap_comes_back_waiting() {
    // The saved cursor at the last column, then the cursor on a wide character's
    // spacer.
    let bytes = "abcdefghij\x1b7\r\n漢字漢字漢";
    let original = fed(10, 6, bytes.as_bytes());
    assert!(original.term.grid().cursor.input_needs_wrap);
    assert!(original.term.grid().saved_cursor.input_needs_wrap);
    trip_of(original);
}

#[test]
fn a_cursor_waiting_to_wrap_over_a_wrapped_row_keeps_the_text_in_place() {
    // The cursor is restored to the last column with a wrap pending, after the row wrapped
    // under it: writing its cell again for the pending wrap clears the wrap, and the rows
    // after it must not move.
    trip(10, 4, b"abcdefghij\x1b7k\x1b8\r\n\n\nlast");
    trip(10, 4, b"abcdefghij\x1b7k\x1b8");
}

#[test]
fn titles_and_their_stack_come_back() {
    let trip = trip(
        20,
        6,
        b"\x1b]2;one\x07\x1b[22t\x1b]2;two\x07\x1b[22t\x1b]2;three\x07",
    );
    assert_eq!(trip.title.as_deref(), Some("three"));
    assert_eq!(
        trip.probed.titles,
        [Some("one".to_owned()), Some("two".to_owned())]
    );
}

#[test]
fn a_synchronized_update_is_applied_as_it_comes() {
    // The begin sequence without its end: a parser that held the bytes back would show a
    // blank screen, and nothing here would ever end the wait.
    let screen = fed(20, 6, b"\x1b[?2026hhello\r\nworld");
    assert_eq!(cells(&screen).len(), 2);
    trip_of(screen);
}

#[test]
fn a_resized_screen_comes_back_at_its_new_size() {
    let text: String = (0..12)
        .map(|n| format!("line number {n} is long\r\n"))
        .collect();
    let mut original = fed(30, 8, text.as_bytes());
    original.resize(12, 5);
    assert_eq!(original.size(), (12, 5));
    trip_of(original);
}

#[test]
fn a_size_of_zero_is_one() {
    let mut screen = screen(0, 0);
    assert_eq!(screen.size(), (1, 1));
    screen.feed(b"abc\r\ndef");
    screen.resize(0, 3);
    assert_eq!(screen.size(), (1, 3));
    let _ = screen.image();
}

#[test]
fn every_mode_bit_is_written_or_named_as_not_written() {
    let mut seen = 0;
    for (name, bit) in TermMode::all().iter_names() {
        if bit.bits().count_ones() != 1 {
            continue;
        }
        seen += 1;
        let written = MODES.iter().any(|(mode, _, _)| *mode == bit);
        assert!(
            written != MODES_NOT_WRITTEN.contains(bit),
            "{name} is written {written}"
        );
    }
    assert_eq!(seen, 23, "a new mode bit needs a place");
}

// ─── random streams ──────────────────────────────────────────────────────────────

/// A small deterministic generator: the streams are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// (No tab: a tab character in the cell a cursor waits after cannot be written as a tab
/// and as the wait at once, a corner of its own. The scenes cover tabs.)
const FRAGMENTS: &[&str] = &[
    "hello",
    "a",
    "é",
    "\r\n",
    "\n",
    "\r",
    "\x08",
    "\x1b[1m",
    "\x1b[2m",
    "\x1b[3m",
    "\x1b[4m",
    "\x1b[4:3m",
    "\x1b[7m",
    "\x1b[9m",
    "\x1b[0m",
    "\x1b[22m",
    "\x1b[31m",
    "\x1b[42m",
    "\x1b[38;5;200m",
    "\x1b[48;2;10;200;30m",
    "\x1b[58;2;1;2;3m",
    "\x1b[39;49m",
    "\x1b[H",
    "\x1b[3;4H",
    "\x1b[2;9H",
    "\x1b[A",
    "\x1b[2B",
    "\x1b[3C",
    "\x1b[2D",
    "\x1b[J",
    "\x1b[1J",
    "\x1b[2J",
    "\x1b[K",
    "\x1b[1K",
    "\x1b[2K",
    "\x1b[2L",
    "\x1b[M",
    "\x1b[3X",
    "\x1b[S",
    "\x1b[T",
    "\x1b[2;5r",
    "\x1b[r",
    // Origin mode is left out: restoring a cursor saved before the region (`ESC 8`)
    // can leave the cursor outside the region with the mode on, and no sequence puts it
    // there (see the writer's limits). The scenes cover the mode.
    "\x1b[?6l",
    "\x1b[?7l",
    "\x1b[?7h",
    "\x1b[4l",
    "\x1b[?25l",
    "\x1b[?25h",
    "\x1b[?1h",
    "\x1b[?1000h",
    "\x1b[?1006h",
    "\x1b[?2004h",
    "\x1b[?1049h",
    "\x1b[?1049l",
    "\x1b7",
    "\x1b8",
    "\x1b(0",
    "\x1b(B",
    "\x1b[3g",
    "\x1bH",
    "\x1b[5G",
    "\x1b]8;id=q;https://x.dev\x07",
    "\x1b]8;;\x07",
    "\x1b]2;a title\x07",
    "\x1b[22t",
    "\x1b[23t",
    "\x1b[3 q",
    "\x1b[>1u",
    "\x1b[<u",
    "\x1b]4;3;rgb:10/20/30\x07",
];

/// Characters of two columns and combining ones. Kept apart from [`SHIFTS`]: moving cells
/// sideways under a wide character (or inserting in front of one) leaves its halves apart
/// or overlapping, a grid no sequence can build, so a stream has one or the other.
const WIDE: &[&str] = &["漢字", "👍", "x\u{0301}", "é"];

/// Sequences that move the cells of a row sideways.
const SHIFTS: &[&str] = &["\x1b[2@", "\x1b[2P", "\x1b[4h", "\x1b[4l"];

/// Streams drawn from the fragments above, with a fixed seed. They found what the scenes
/// did not think of (a blank scrolled in with the wrap's colour, a tab cell's background,
/// a wide character whose second half was erased); a longer run finds states no sequence
/// can build — wide characters overlapping after erases — which the writer does not try to
/// reproduce.
#[test]
fn random_streams_round_trip() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for run in 0..600 {
        let columns = 4 + rng.below(20) as u16;
        let rows = 3 + rng.below(8) as u16;
        let extra = if rng.below(2) == 0 { WIDE } else { SHIFTS };
        let mut stream = String::new();
        for _ in 0..(10 + rng.below(70)) {
            let pick = rng.below(FRAGMENTS.len() + extra.len());
            let fragment = FRAGMENTS
                .get(pick)
                .or_else(|| extra.get(pick - FRAGMENTS.len()));
            if let Some(fragment) = fragment {
                stream.push_str(fragment);
            }
        }
        let original = fed(columns, rows, stream.as_bytes());
        let result = std::panic::catch_unwind(|| trip_of(original));
        assert!(result.is_ok(), "run {run}, {columns}x{rows}: {stream:?}");
    }
}

// ─── the screen, live ────────────────────────────────────────────────────────────

const STREAM: &str = "ab\x1b[1;31mred\x1b[0m 👍 é\x1b]2;title\x07\x1b[2;3Hz\x1bP1$qm\x1b\\\r\nnext\
                      \x1b_Gq=2;AAAA\x1b\\ \x1b[?1049hvim\x1b[?1049l tail";

/// The bytes the writer gives for a screen (which spends it), for comparing two screens.
fn written(mut screen: Screen) -> String {
    lossy(&encoded(&mut screen).0)
}

#[test]
fn a_stream_cut_anywhere_comes_back_whole_with_its_tail() {
    let stream = STREAM.as_bytes();
    let expected = written(fed(20, 6, stream));
    for cut in 0..=stream.len() {
        // The reader's reads are any split of the bytes it got.
        let mut old = screen(20, 6);
        old.feed(stream.get(..cut / 2).unwrap_or_default());
        old.feed(stream.get(cut / 2..cut).unwrap_or_default());
        let rest = stream.get(cut..).unwrap_or_default();

        // The client that gets the image, then the bytes after the cut.
        let image = old.image();
        let tail = old.tail.bytes().to_vec();
        assert!(image.ends_with(&tail), "cut at {cut}");
        let mut client = screen(20, 6);
        client.feed(&image);
        client.feed(rest);
        assert_eq!(
            written(client),
            expected,
            "cut at {cut}, tail {:?}",
            lossy(&tail)
        );

        // And the screen the image was taken of goes on as if nothing happened.
        old.feed(rest);
        assert_eq!(written(old), expected, "cut at {cut} on the live screen");
    }
}

#[test]
fn an_image_taken_twice_is_the_same_bytes() {
    let mut screen = fed(20, 6, STREAM.as_bytes());
    let first = screen.image();
    let second = screen.image();
    assert_eq!(lossy(&first), lossy(&second));
}

#[test]
fn feeding_after_an_image_is_feeding_without_it() {
    let (head, rest) = STREAM.as_bytes().split_at(30);
    let mut imaged = fed(20, 6, head);
    let _ = imaged.image();
    imaged.feed(rest);
    let plain = fed(20, 6, STREAM.as_bytes());
    assert_eq!(readable(&imaged), readable(&plain));
    assert_eq!(cells(&imaged), cells(&plain));
    assert_eq!(imaged.title(), plain.title());
}

#[test]
fn a_program_that_asks_gets_the_terminals_answer() {
    let mut screen = screen(20, 6);
    screen.feed(b"x\x1b[5;3H\x1b[6n");
    assert_eq!(lossy(&screen.take_replies()), "\x1b[5;3R");
    assert!(screen.take_replies().is_empty());
    screen.feed(b"\x1b[c");
    assert!(lossy(&screen.take_replies()).starts_with("\x1b[?"));
}

#[test]
fn the_questions_a_program_asks_a_terminal_are_answered() {
    let answer = |question: &str| {
        let mut screen = screen(20, 6);
        screen.feed(question.as_bytes());
        lossy(&screen.take_replies())
    };
    // Device attributes (both spellings), status, size in characters, mode reports and the
    // kitty keyboard query.
    // Who it is: bateri.
    assert_eq!(answer("\x1b[c"), "\x1b[?62;22c");
    assert_eq!(answer("\x1bZ"), "\x1b[?62;22c");
    assert!(answer("\x1b[>c").starts_with("\x1b[>"));
    assert_eq!(answer("\x1b[5n"), "\x1b[0n");
    assert_eq!(answer("\x1b[18t"), "\x1b[8;6;20t");
    assert_eq!(answer("\x1b[?7$p"), "\x1b[?7;1$y");
    assert_eq!(answer("\x1b[4$p"), "\x1b[4;2$y");
    assert_eq!(answer("\x1b[?u"), "\x1b[?0u");
    // The size in pixels is the owner's to give; nobody here knows the cell.
    assert_eq!(answer("\x1b[14t"), "");
}

#[test]
fn an_image_leaves_the_answers_waiting_and_adds_none() {
    let mut screen = fed(20, 6, b"\x1b[4;2H\x1b[6n\x1b[>1u\x1b[?1049hq");
    let _ = screen.image();
    assert_eq!(lossy(&screen.take_replies()), "\x1b[4;2R");
    let _ = screen.image();
    assert!(screen.take_replies().is_empty());
}

#[test]
fn questions_that_need_the_owner_get_no_answer() {
    let mut screen = screen(20, 6);
    // The foreground colour, the clipboard.
    screen.feed(b"\x1b]10;?\x07\x1b]52;c;?\x07");
    assert!(screen.take_replies().is_empty());
}

#[test]
fn answers_nobody_takes_are_bounded() {
    let mut screen = screen(20, 6);
    let questions = "\x1b[6n".repeat(40_000);
    screen.feed(questions.as_bytes());
    assert_eq!(screen.take_replies().len(), super::REPLY_LIMIT);
}

#[test]
fn the_title_is_the_programs_last() {
    let mut screen = screen(20, 6);
    assert_eq!(screen.title(), None);
    screen.feed(b"\x1b]2;vim\x07");
    assert_eq!(screen.title().as_deref(), Some("vim"));
    let _ = screen.image();
    assert_eq!(screen.title().as_deref(), Some("vim"));
}

// ─── the cut sequence ────────────────────────────────────────────────────────────

fn tail_of(bytes: &[u8]) -> Vec<u8> {
    let mut tail = Tail::default();
    tail.feed(bytes);
    tail.bytes().to_vec()
}

#[test]
fn the_tail_holds_only_what_has_not_taken_effect() {
    // A line feed vte executed inside the CSI is not replayed.
    assert_eq!(tail_of(b"x\x1b[3\n1"), b"\x1b[31");
    // An ESC ends the OSC and starts a new sequence.
    assert_eq!(tail_of(b"\x1b]2;t\x1b"), b"\x1b");
    assert_eq!(tail_of("a\u{1F44D}".as_bytes()), b"");
    assert_eq!(tail_of(&"a\u{1F44D}".as_bytes()[..3]), &[0xf0, 0x9f]);
    assert_eq!(tail_of(b"\x1b[0m"), b"");
    assert_eq!(tail_of(b"\x1b]8;;x\x07"), b"");
    assert_eq!(tail_of(b"\x1b\x1b["), b"\x1b[");
    // `0x9c` ends a DCS passthrough, not an APC: there it is a UTF-8 continuation byte
    // (`Ŝ`).
    assert_eq!(tail_of(b"\x1bPq\x9c"), b"");
    assert_eq!(tail_of("\x1b_Ŝ".as_bytes()), "\x1b_Ŝ".as_bytes());
    assert_eq!(tail_of(b"\x1bP1<q\x9c"), b"\x1bP1<q\x9c");
}

/// Counts the application program commands a parser completes.
#[derive(Default)]
struct Ends(u32);

impl alacritty_terminal::vte::ansi::Handler for Ends {
    fn apc_end(&mut self, cancelled: bool) {
        if !cancelled {
            self.0 += 1;
        }
    }
}

#[test]
fn a_command_cut_anywhere_is_completed_once_by_the_parser_that_gets_its_tail() {
    // Two commands, a cancelled one and one whose `ESC` is cut from its `\`.
    let stream: &[u8] =
        b"a\x1b_Ga=t,i=1;AAAA\x1b\\b\x1b_Gq=2;BB\x18c\x1b_Gm=0;CC\x1b\\\x1b_G;D\x1b[1mx";
    let ends = |bytes: &[u8]| {
        let mut parser: Processor<NoSync> = Processor::new();
        let mut ends = Ends::default();
        parser.advance(&mut ends, bytes);
        ends.0
    };
    assert_eq!(ends(stream), 2);
    for cut in 0..=stream.len() {
        let head = stream.get(..cut).unwrap_or_default();
        let carried = [
            tail_of(head).as_slice(),
            stream.get(cut..).unwrap_or_default(),
        ]
        .concat();
        assert_eq!(
            ends(head) + ends(&carried),
            ends(stream),
            "cut at {cut}, tail {:?}",
            lossy(&tail_of(head))
        );
    }
}

#[test]
fn the_tail_keeps_a_command_open_past_its_esc_until_the_next_byte() {
    assert_eq!(tail_of(b"\x1b_Ga=t;AA\x1b"), b"\x1b_Ga=t;AA\x1b");
    assert_eq!(tail_of(b"\x1b_Ga=t;AA\x1b\\"), b"");
    // Cancelled: the byte after the `ESC` begins a sequence of its own.
    assert_eq!(tail_of(b"\x1b_Ga=t;AA\x1b[1"), b"\x1b[1");
    assert_eq!(tail_of(b"\x1b_Ga=t;AA\x1b_Gb"), b"\x1b_Gb");
    assert_eq!(tail_of(b"\x1b_Ga=t;AA\x1b\x18"), b"");
    // A command that is not ours is not held open past its `ESC`.
    assert_eq!(tail_of(b"\x1bXjunk\x1b"), b"\x1b");
}

#[test]
fn a_command_that_never_ends_does_not_grow_the_tail_without_end() {
    const SMALL: usize = 1 << 20;
    let mut tail = Tail::with_apc_keep(SMALL);
    tail.feed(b"\x1b_Ga=t;");
    let chunk = vec![b'A'; 1 << 18];
    for _ in 0..(SMALL >> 18) + 2 {
        tail.feed(&chunk);
    }
    assert_eq!(tail.bytes().len(), SMALL);
    tail.feed(b"\x1b\\");
    assert!(tail.bytes().is_empty());
}

#[test]
fn a_command_the_receiver_takes_reaches_it_whole() {
    // The largest graphics command bateri accepts is 64 MiB of payload; the limit leaves
    // that and a header, so a command that terminal takes is never cut short.
    let (_, apc_keep) = KEEP_LIMITS;
    assert!(apc_keep >= (64 << 20) + b"\x1b_Ga=T,f=100,m=0;".len());
}

#[test]
fn a_large_osc_does_not_pin_the_tails_capacity() {
    let (tail_keep, _) = KEEP_LIMITS;
    let mut tail = Tail::default();
    let mut osc = b"\x1b]52;c;".to_vec();
    osc.extend(std::iter::repeat_n(b'A', 100_000));
    tail.feed(&osc);
    assert!(tail.bytes().len() > 100_000);
    tail.feed(b"\x07");
    assert!(tail.capacity() <= tail_keep);
}

// ─── the modes the emulator drops, and forgetting the scrollback ─────────────────

const NONE: Kept = Kept {
    pixel_mouse: false,
    resize_reports: false,
};
const PIXEL: Kept = Kept {
    pixel_mouse: true,
    resize_reports: false,
};
const REPORTS: Kept = Kept {
    pixel_mouse: false,
    resize_reports: true,
};
const BOTH: Kept = Kept {
    pixel_mouse: true,
    resize_reports: true,
};

fn kept_after(bytes: &[u8]) -> Kept {
    let mut tail = Tail::default();
    tail.feed(bytes);
    tail.kept()
}

fn has(image: &[u8], needle: &[u8]) -> bool {
    image.windows(needle.len()).any(|window| window == needle)
}

#[test]
fn the_stream_turns_the_modes_the_emulator_drops_on_and_off() {
    assert_eq!(kept_after(b""), NONE);
    assert_eq!(kept_after(b"\x1b[?1016h"), PIXEL);
    assert_eq!(kept_after(b"\x1b[?2048h"), REPORTS);
    // A list names every mode in it, the others among them.
    assert_eq!(kept_after(b"\x1b[?1000;1016;1006;2048h"), BOTH);
    assert_eq!(kept_after(b"\x1b[?1016h\x1b[?2048h\x1b[?1016l"), REPORTS);
    assert_eq!(kept_after(b"\x1b[?1016;2048h\x1b[?2048;1016l"), NONE);
    // The parser reads a number as it is: leading zeros, and the first of a subparameter.
    assert_eq!(kept_after(b"\x1b[?01016h"), PIXEL);
    assert_eq!(kept_after(b"\x1b[?1016:1h"), PIXEL);
    assert_eq!(kept_after(b"\x1b[?5:2048h"), NONE);
    // The text between is whatever else happened: text, controls the parser executes.
    assert_eq!(kept_after(b"x\x1b[?10\n16\x07hy"), PIXEL);
}

#[test]
fn what_the_parser_would_not_dispatch_is_not_followed() {
    for ignored in [
        // Not a private mode, or not set or reset.
        &b"\x1b[1016h"[..],
        b"\x1b[?1016$p",
        b"\x1b[?1016p",
        b"\x1b[?1016m",
        // A marker after the parameters, an intermediate before them, a byte that is none.
        b"\x1b[?1?1016h",
        b"\x1b[1;?1016h",
        b"\x1b[?$1016h",
        b"\x1b[>1016h",
        b"\x1b[?1016 h",
        b"\x1b[?1016x6h",
        // A number that is not 1016 or 2048 after saturating, and one that is empty.
        b"\x1b[?71016h",
        b"\x1b[?;h",
        // Another string with the bytes in it.
        b"\x1b]0;[?1016h\x07",
        b"\x1b_G[?1016h\x1b\\",
        b"\x1bP1$r[?1016h\x1b\\",
        // A cancelled one.
        b"\x1b[?10\x1816h",
        b"\x1b[?10\x1a16h",
    ] {
        assert_eq!(kept_after(ignored), NONE, "{:?}", lossy(ignored));
    }
    // The parser keeps 32 parameters, the last of a list one of them.
    let list = |separators: usize| {
        let mut sequence = b"\x1b[?1016".to_vec();
        sequence.extend(b";0".repeat(separators));
        sequence.push(b'h');
        sequence
    };
    assert_eq!(kept_after(&list(31)), PIXEL);
    assert_eq!(kept_after(&list(32)), NONE);
}

#[test]
fn a_full_reset_turns_them_off_and_nothing_else_does() {
    assert_eq!(kept_after(b"\x1b[?1016h\x1b[?2048h\x1bc"), NONE);
    assert_eq!(kept_after(b"\x1bc\x1b[?1016h"), PIXEL);
    // `ESC ( c` designates a character set; the soft reset and the screen switches leave
    // the modes where they are.
    assert_eq!(kept_after(b"\x1b[?1016h\x1b(c"), PIXEL);
    assert_eq!(
        kept_after(b"\x1b[?1016h\x1b[!p\x1b[?1049h\x1b[?1049l\x1b[2J"),
        PIXEL
    );
}

#[test]
fn the_modes_are_followed_however_the_stream_is_cut() {
    let stream =
        b"ab\x1b[?1000;10\x1b[?1016h16;2048h\x1b[?2048l\x1b[?1\x1b[?1016l\x1b[?1016;2048hc";
    let whole = kept_after(stream);
    assert_eq!(whole, BOTH);
    for piece in [1, 2, 3, 7] {
        let mut tail = Tail::default();
        for chunk in stream.chunks(piece) {
            tail.feed(chunk);
        }
        assert_eq!(tail.kept(), whole, "pieces of {piece}");
    }
}

#[test]
fn the_image_turns_on_what_the_stream_turned_on() {
    let rich = b"\x1b[1;31mred\x1b[0m text\r\n\x1b]0;a title\x07\x1b[?1000h\x1b[?1006h";
    for (modes, written) in [
        (&b""[..], &[][..]),
        (b"\x1b[?1016h", &[&b"\x1b[?1016h"[..]][..]),
        (b"\x1b[?2048h", &[&b"\x1b[?2048h"[..]][..]),
        (
            b"\x1b[?2048;1016h",
            &[&b"\x1b[?1016h"[..], &b"\x1b[?2048h"[..]][..],
        ),
        (b"\x1b[?1016h\x1b[?2048h\x1b[?1016;2048l", &[][..]),
        (b"\x1b[?1016h\x1b[?2048h\x1bc", &[][..]),
    ] {
        let mut stream = rich.to_vec();
        stream.extend_from_slice(modes);
        let mut original = fed(30, 6, &stream);
        let image = original.image();
        for needle in [&b"\x1b[?1016h"[..], b"\x1b[?2048h"] {
            assert_eq!(
                has(&image, needle),
                written.contains(&needle),
                "{:?}: {:?}",
                lossy(modes),
                lossy(&image)
            );
        }
        // A blank screen fed the image shows what the original showed, has the modes the
        // same, and writes the image again byte for byte; the screen that wrote it still
        // has them, which is the rebuild from its own image reading them back.
        let mut replayed = fed(30, 6, &image);
        assert_eq!(replayed.tail.kept(), original.tail.kept());
        assert_eq!(readable(&replayed), readable(&original));
        assert_same_bytes(&replayed.image(), &image);
        assert_same_bytes(&original.image(), &image);
    }
}

#[test]
fn the_image_ends_with_the_open_sequence_and_the_modes_come_before_it() {
    let mut screen = fed(30, 6, b"hi\x1b[?1016h\x1b[?20");
    let image = screen.image();
    assert!(image.ends_with(b"\x1b[?20"), "{:?}", lossy(&image));
    assert!(has(&image, b"\x1b[?1016h"));
    // The sequence the stream stopped in goes on from where it stood.
    screen.feed(b"48h");
    assert_eq!(screen.tail.kept(), BOTH);
    let mut replayed = fed(30, 6, &image);
    replayed.feed(b"48h");
    assert_eq!(replayed.tail.kept(), BOTH);
}

fn numbered(count: usize) -> Vec<u8> {
    (1..=count)
        .flat_map(|n| format!("row{n:02}\r\n").into_bytes())
        .collect()
}

#[test]
fn forgetting_the_history_keeps_the_screen_and_what_scrolls_off_after() {
    let mut screen = fed(10, 3, &numbered(20));
    let before = screen.text(HISTORY, false);
    assert!(before.len() > 3, "there is history: {before:?}");
    let shown = screen.text(0, false);
    assert!(lossy(&screen.image()).contains("row01"));

    screen.forget_history();
    assert_eq!(
        screen.text(HISTORY, false),
        shown,
        "only the screen is left"
    );
    let image = lossy(&screen.image());
    assert!(
        !image.contains("row01") && !image.contains("row16"),
        "{image:?}"
    );
    assert!(image.contains("row20"), "the screen stayed: {image:?}");

    // What scrolls off from now on is kept, and the stream goes on as it did.
    screen.feed(b"new1\r\nnew2\r\n");
    let after = screen.text(HISTORY, false);
    assert_eq!(after.len(), shown.len() + 2, "{after:?}");
    assert_eq!(after.first().map(String::as_str), Some("row19"));

    // Forgetting nothing is nothing.
    let mut blank = fed(10, 3, b"");
    blank.forget_history();
    assert_eq!(
        blank.text(HISTORY, false),
        fed(10, 3, b"").text(HISTORY, false)
    );
}

#[test]
fn a_forget_while_a_program_holds_the_alternate_screen_waits_for_it_to_give_it_back() {
    let mut screen = fed(10, 3, &numbered(20));
    screen.feed(b"\x1b[?1049halt\r\n");
    screen.forget_history();
    // The primary screen is out of reach: nothing is done, nothing is lost.
    screen.feed(b"more alt\r\n");
    assert!(screen.forgetting);
    screen.feed(b"\x1b[?1049l");
    assert!(!screen.forgetting);
    let text = screen.text(HISTORY, false);
    assert_eq!(
        text.len(),
        3,
        "the history is gone, the screen is back: {text:?}"
    );
    assert_eq!(text.last().map(String::as_str), Some(""));
    assert!(text.iter().any(|row| row == "row20"), "{text:?}");

    // A program that leaves without a forget asked leaves the history alone.
    let mut other = fed(10, 3, &numbered(20));
    other.feed(b"\x1b[?1049halt\r\n\x1b[?1049l");
    assert!(other.text(HISTORY, false).len() > 3);
}

// ─── the shell's marks ───────────────────────────────────────────────────────────────

/// The marks a tail keeps after `bytes`, as text, in the order they came.
fn marks_after(bytes: &[u8]) -> Vec<String> {
    let mut tail = Tail::default();
    tail.feed(bytes);
    marks_of(&tail)
}

fn marks_of(tail: &Tail) -> Vec<String> {
    tail.marks().in_order().into_iter().map(lossy).collect()
}

/// A zsh with bateri's integration: a first prompt, a command that runs and ends, and the
/// prompt after it with a line being typed.
const SHELL: &[u8] = b"\x1b]133;A;bt_block=1\x07\x1b]7;file:///Users/me\x07\
\x1b]8133;b;bWFpbg==\x07\x1b]8;;bateri://block/1\x07  \x1b]133;B\x07\x1b]8133;w\x07\
\x1b]8133;u;0;;;;\x07\x1b]8133;u;4;;YnRvcA==;;\x07\x1b]8133;e\x07btop\r\n\x1b]133;C\x07\
\x1b[?1049hthe program\x1b[?1049l\x1b]133;D;0;bt_block=1\x07\x1b]133;A;bt_block=2\x07\
\x1b]7;file:///Users/me/src\x07\x1b]8133;b;bWFpbg==\x07\x1b]8;;bateri://block/2\x07  \
\x1b]133;B\x07\x1b]8133;w\x07\x1b]8133;u;2;;bHM=;;\x07";

#[test]
fn the_marks_a_shell_leaves_are_kept_in_the_order_they_came() {
    assert_eq!(
        marks_after(SHELL),
        [
            "133;A;bt_block=1",
            "133;B",
            "8133;e",
            "133;C",
            "133;D;0;bt_block=1",
            "133;A;bt_block=2",
            "7;file:///Users/me/src",
            "8133;b;bWFpbg==",
            "133;B",
            "8133;w",
            "8133;u;2;;bHM=;;",
        ]
    );
    // The first prompt's dock marks are the ones the second prompt's replaced; the line
    // that finished (`e`) stays, before the prompt that came after it.
    let mut finished = SHELL.to_vec();
    finished.extend_from_slice(b"\x1b]8133;e\x07");
    assert_eq!(
        marks_after(&finished).last().map(String::as_str),
        Some("8133;e")
    );
    assert!(marks_after(b"plain text\r\n\x1b[1mbold\x1b[0m").is_empty());
}

#[test]
fn the_image_tells_the_marks_again_after_the_modes_and_before_the_open_sequence() {
    let mut stream = SHELL.to_vec();
    stream.extend_from_slice(b"\x1b[?1016h\x1b]8133;u;3;;bHM=");
    let mut original = fed(40, 8, &stream);
    let marks = marks_of(&original.tail);
    let image = original.image();
    let told: Vec<u8> = marks
        .iter()
        .flat_map(|mark| [b"\x1b]".as_slice(), mark.as_bytes(), b"\x07"].concat())
        .collect();
    assert!(
        image.ends_with(&[told.as_slice(), b"\x1b]8133;u;3;;bHM="].concat()),
        "{:?}",
        lossy(&image)
    );
    let modes = image
        .windows(8)
        .position(|window| window == b"\x1b[?1016h")
        .expect("the modes are written");
    assert!(modes + 8 <= image.len() - told.len() - 16);
    // The screen the image builds keeps the same marks and writes the same image; so does
    // the screen that wrote it, which is built from it again.
    let mut replayed = fed(40, 8, &image);
    assert_eq!(marks_of(&replayed.tail), marks);
    assert_eq!(readable(&replayed), readable(&original));
    assert_same_bytes(&replayed.image(), &image);
    assert_eq!(marks_of(&original.tail), marks);
    assert_same_bytes(&original.image(), &image);
    // The line goes on where it stood, in both.
    original.feed(b";;\x07");
    replayed.feed(b";;\x07");
    assert_eq!(marks_of(&original.tail), marks_of(&replayed.tail));
    assert_eq!(
        marks_of(&original.tail).last().map(String::as_str),
        Some("8133;u;3;;bHM=;;")
    );
}

#[test]
fn a_dock_mark_is_kept_as_the_last_of_its_kind_and_a_remote_shells_apart() {
    assert_eq!(
        marks_after(
            b"\x1b]8133;u;1;;YQ==;;\x07\x1b]8133;bt_remote=1.2.3;u;1;;Yg==;;\x07\
\x1b]8133;u;2;;YWE=;;\x07\x1b]8133;bt_remote=1.2.4;w\x07\x1b]8133;bt_remote=1.2.4;u;0;;;;\x07"
        ),
        [
            "8133;u;2;;YWE=;;",
            "8133;bt_remote=1.2.4;w",
            "8133;bt_remote=1.2.4;u;0;;;;",
        ]
    );
    // What happened once is not told again, nor what is not a kind.
    assert!(
        marks_after(
            b"\x1b]8133;f;nokablo\x07\x1b]8133;bt_remote=1.2.3;i;up;ab12\x07\x1b]8133;x\x07\
\x1b]8133;uu\x07\x1b]8133\x07\x1b]8133;\x07\x1b]8133;a=b\x07"
        )
        .is_empty()
    );
    // A line too long for a terminal to take leaves no line of its kind, not the one before.
    let mut long = b"\x1b]8133;w\x07\x1b]8133;u;1;;YQ==;;\x07\x1b]8133;u;0;;".to_vec();
    long.extend(std::iter::repeat_n(b'Q', DOCK_LIMIT));
    long.extend_from_slice(b";;\x07");
    assert_eq!(marks_after(&long), ["8133;w"]);
}

#[test]
fn each_host_keeps_its_last_directory_and_only_the_newest_hosts_are_kept() {
    assert_eq!(
        marks_after(
            b"\x1b]7;file:///a\x07\x1b]7;file://server/srv\x07\x1b]7;file:///b\x07\
\x1b]7;kitty-shell-cwd://x/y\x07"
        ),
        [
            "7;file://server/srv",
            "7;file:///b",
            "7;kitty-shell-cwd://x/y"
        ]
    );
    let hosts: Vec<u8> = (0..=DIRECTORY_HOSTS)
        .flat_map(|n| format!("\x1b]7;file://host{n}/dir\x07").into_bytes())
        .collect();
    let kept = marks_after(&hosts);
    assert_eq!(kept.len(), DIRECTORY_HOSTS);
    assert_eq!(kept.first().map(String::as_str), Some("7;file://host1/dir"));
}

#[test]
fn the_oldest_prompt_marks_go_past_the_bound_and_a_mark_too_long_is_not_kept() {
    let commands = PROMPT_BYTES / 40;
    let stream: Vec<u8> = (1..=commands)
        .flat_map(|n| {
            format!("\x1b]133;A;bt_block={n}\x07\x1b]133;B\x07\x1b]133;C\x07\x1b]133;D;0;bt_block={n}\x07")
                .into_bytes()
        })
        .collect();
    let kept = marks_after(&stream);
    let bytes: usize = kept.iter().map(String::len).sum();
    assert!(bytes <= PROMPT_BYTES, "{bytes}");
    assert!(bytes > PROMPT_BYTES - 32, "{bytes}");
    assert_eq!(
        kept.last().map(String::as_str),
        Some(format!("133;D;0;bt_block={commands}").as_str())
    );
    assert!(!kept.iter().any(|mark| mark == "133;A;bt_block=1"));

    let mut long = b"\x1b]133;A;bt_block=1\x07\x1b]133;D;0;".to_vec();
    long.extend(std::iter::repeat_n(b'x', MARK_LIMIT));
    long.push(0x07);
    assert_eq!(marks_after(&long), ["133;A;bt_block=1"]);
}

#[test]
fn a_mark_is_one_the_parser_would_dispatch() {
    // The four ends a sequence has, and the C0 controls inside it left out.
    assert_eq!(
        marks_after(b"\x1b]133;A\x1b\\\x1b]133;B\x18\x1b]133;C\x1a\x1b]133;D;\r0\x07"),
        ["133;A", "133;B", "133;C", "133;D;0"]
    );
    // The bytes in another string, a number that is not one of these, a cancelled escape.
    for ignored in [
        &b"\x1bP1$r\x1b]133;A"[..],
        b"\x1b_G]133;A\x1b\\",
        b"\x1b]0133;A\x07",
        b"\x1b]1337;A\x07",
        b"\x1b]133",
        b"\x1b]0;133;A\x07",
    ] {
        assert!(
            marks_after(ignored).is_empty(),
            "{:?}: {:?}",
            lossy(ignored),
            marks_after(ignored)
        );
    }
    // However the stream is cut.
    let whole = marks_after(SHELL);
    for piece in [1, 2, 3, 7, 64] {
        let mut tail = Tail::default();
        for chunk in SHELL.chunks(piece) {
            tail.feed(chunk);
        }
        assert_eq!(marks_of(&tail), whole, "pieces of {piece}");
    }
}

#[test]
fn a_reset_and_a_forget_leave_the_marks_where_they_are() {
    let mut screen = fed(20, 3, SHELL);
    let marks = marks_of(&screen.tail);
    screen.feed(b"\x1bc");
    assert_eq!(marks_of(&screen.tail), marks);
    screen.feed(&numbered(10));
    screen.forget_history();
    assert_eq!(marks_of(&screen.tail), marks);
    let image = screen.image();
    assert!(
        has(&image, b"\x1b]133;A;bt_block=2\x07"),
        "{:?}",
        lossy(&image)
    );
}

/// Where each of `marks` is in `image`, each once.
fn told_once(image: &[u8], marks: &[&[u8]]) -> Vec<usize> {
    marks
        .iter()
        .map(|mark| {
            let at: Vec<usize> = image
                .windows(mark.len())
                .enumerate()
                .filter(|(_, window)| window == mark)
                .map(|(at, _)| at)
                .collect();
            assert_eq!(
                at.len(),
                1,
                "{:?} in {:?}",
                String::from_utf8_lossy(mark),
                String::from_utf8_lossy(image)
            );
            at[0]
        })
        .collect()
}

#[test]
fn a_screen_takes_the_marks_the_one_before_it_left_and_tells_them_once() {
    let mut before = Screen::new(80, 24, 100);
    before.feed(
        b"\x1b]133;A;bt_block=1\x07\x1b]7;file:///first\x07\x1b]8133;u;typed\x07\
          \x1b]8133;b;main\x07\x1b]133;C\x07output\r\n",
    );
    let left = before.marks_left();
    assert!(
        !left.windows(5).any(|window| window == b"typed"),
        "the typed line is not written down"
    );

    // The next screen has read the part of the stream the ring still holds, which holds the
    // last of those marks; the stream after them says the command ended.
    let mut next = Screen::new(80, 24, 100);
    next.feed(b"\x1b]133;C\x07output\r\n");
    next.take_marks(&left, b"more\r\n\x1b]133;D;0;bt_block=1\x07");
    let image = next.image();
    let at = told_once(
        &image,
        &[
            b"\x1b]133;A;bt_block=1\x07",
            b"\x1b]7;file:///first\x07",
            b"\x1b]8133;b;main\x07",
            b"\x1b]133;C\x07",
            b"\x1b]133;D;0;bt_block=1\x07",
        ],
    );
    assert!(at.is_sorted(), "{at:?}");
}

#[test]
fn a_screen_keeps_the_line_being_typed_only_when_it_is_the_newest_it_read() {
    let left = b"\x1b]133;A;bt_block=2\x07\x1b]133;B\x07";
    let mut typing = Screen::new(80, 24, 100);
    typing.feed(b"\x1b]133;B\x07\x1b]8133;u;live\x07");
    typing.take_marks(left, b"");
    let image = typing.image();
    let at = told_once(
        &image,
        &[
            b"\x1b]133;A;bt_block=2\x07",
            b"\x1b]133;B\x07",
            b"\x1b]8133;u;live\x07",
        ],
    );
    assert!(at.is_sorted(), "{at:?}");

    // A prompt came after it: that line is over, and telling it last would bring it back.
    let mut over = Screen::new(80, 24, 100);
    over.feed(b"\x1b]8133;u;gone\x07\x1b]133;A;bt_block=2\x07");
    over.take_marks(left, b"");
    let image = over.image();
    assert!(!image.windows(4).any(|window| window == b"gone"));
}

// ─── what the stream says of the program that runs ──────────────────────────────────

fn status_after(bytes: &[u8]) -> Status {
    fed(80, 24, bytes).status().clone()
}

fn state_of(status: &Status, id: &str) -> Option<State> {
    status.records().get(id).map(|record| record.state)
}

/// What two statuses say, leaving out how many times each changed on its way there.
fn same_status(a: &Status, b: &Status) {
    assert_eq!(a.records(), b.records());
    assert_eq!(
        (a.known(), a.bells(), a.notices(), a.notice(), a.running()),
        (b.known(), b.bells(), b.notices(), b.notice(), b.running())
    );
    assert_eq!((a.ended(), a.exit()), (b.ended(), b.exit()));
}

#[test]
fn reports_are_kept_as_records_the_way_the_terminal_reads_them() {
    // "Refactor" / "Allow edit?" / "Next".
    let mut screen = screen(80, 24);
    screen.feed(b"\x1b]7501;state=working:title=UmVmYWN0b3I=\x07");
    let record = screen.status().records().get("").expect("a record").clone();
    assert_eq!(record.state, State::Working);
    assert_eq!(record.title.as_deref(), Some("Refactor"));
    screen.feed(b"\x1b]7501;state=blocked:kind=permission:msg=QWxsb3cgZWRpdD8=\x1b\\");
    let record = screen.status().records().get("").expect("a record");
    assert_eq!(record.state, State::Blocked);
    assert_eq!(record.msg.as_deref(), Some("Allow edit?"));
    assert_eq!(record.title, None, "a report replaces its record");
    assert!(record.entered > 1, "a new state starts its clock");
    let entered = record.entered;
    screen.feed(b"\x1b]7501;state=blocked:id=sub:app=codex\x07\x1b]7501;state=blocked\x07");
    let status = screen.status();
    assert_eq!(status.records().len(), 2);
    assert_eq!(status.records().effective_app("sub"), Some("codex"));
    assert_eq!(
        status.records().get("").map(|record| record.entered),
        Some(entered),
        "a repeated state keeps when it was entered"
    );
    screen.feed(b"\x1b]7501;state=clear\x07");
    assert!(screen.status().records().is_empty());
    assert!(screen.status().known());
}

#[test]
fn a_report_cut_into_any_reads_is_read_once() {
    let stream: &[u8] = b"text\x1b]7501;state=working:app=claude:title=UmVmYWN0b3I=\x07more\
        \x1b]7501;state=blocked:id=a/b\x1b\\\x1b]9;4;1;5\x07\x1b]9;done\x07\x1b]777;notify;t;b\x07";
    let whole = status_after(stream);
    assert_eq!(whole.records().len(), 2);
    assert_eq!(whole.notices(), 2);
    for first in 0..=stream.len() {
        let mut cut = screen(80, 24);
        let (head, rest) = stream.split_at(first);
        cut.feed(head);
        cut.feed(rest);
        assert_eq!(*cut.status(), whole, "one cut at {first}");
    }
    let mut bytewise = screen(80, 24);
    for byte in stream {
        bytewise.feed(&[*byte]);
    }
    assert_eq!(*bytewise.status(), whole);
}

#[test]
fn a_report_over_its_limit_is_dropped_and_the_sequence_after_it_is_read() {
    let mut stream = b"\x1b]7501;state=working:title=".to_vec();
    stream.extend(std::iter::repeat_n(b'Q', STATUS_PAYLOAD_LIMIT + 1));
    stream.extend_from_slice(b"\x07\x1b]7501;state=idle:id=next\x07");
    let status = status_after(&stream);
    assert_eq!(status.records().len(), 1);
    assert_eq!(state_of(&status, "next"), Some(State::Idle));
}

#[test]
fn a_report_the_protocol_drops_changes_nothing() {
    let mut screen = fed(80, 24, b"\x1b]7501;state=working:app=claude-code\x07");
    let before = screen.status().clone();
    for bad in [
        &b"\x1b]7501;state=working:app=bad name\x07"[..],
        b"\x1b]7501;state=sleeping\x07",
        b"\x1b]7501;state=blocked:msg=!!!!\x07",
        b"\x1b]7501;state=working:id=a//b\x07",
        b"\x1b]7501;?\x07",
        b"\x1b]7501\x07",
    ] {
        screen.feed(bad);
        assert_eq!(*screen.status(), before, "{:?}", lossy(bad));
    }
    assert_eq!(
        screen
            .status()
            .records()
            .get("")
            .and_then(|r| r.app.as_deref()),
        Some("claude-code")
    );
}

#[test]
fn the_progress_bar_stands_in_for_the_root_record_until_a_program_reports() {
    let mut screen = screen(80, 24);
    screen.feed(b"\x1b]9;4;1;40\x07");
    let record = screen.status().records().get("").expect("a record");
    assert_eq!((record.state, record.progress), (State::Working, Some(40)));
    screen.feed(b"\x1b]9;4;0\x07");
    assert!(screen.status().records().is_empty());
    assert_eq!(
        screen.status().notices(),
        0,
        "a progress bar is no notification"
    );
    screen.feed(b"\x1b]7501;state=idle\x07\x1b]9;4;1;5\x07");
    assert_eq!(
        state_of(screen.status(), ""),
        Some(State::Idle),
        "the program speaks for itself"
    );
    // A full reset brings the stand-in back.
    screen.feed(b"\x1bc\x1b]9;4;3\x07");
    assert_eq!(state_of(screen.status(), ""), Some(State::Working));
}

#[test]
fn notifications_are_counted_and_the_last_one_is_kept() {
    let mut screen = screen(80, 24);
    screen.feed(b"\x1b]9;build finished\x07");
    assert_eq!(screen.status().notices(), 1);
    assert_eq!(
        screen.status().notice(),
        Some(&Notice {
            title: None,
            body: "build finished".into()
        })
    );
    screen.feed(b"\x1b]777;notify;CI;tests passed; 3 skipped\x07");
    assert_eq!(screen.status().notices(), 2);
    assert_eq!(
        screen.status().notice(),
        Some(&Notice {
            title: Some("CI".into()),
            body: "tests passed; 3 skipped".into()
        })
    );
    // ConEmu's commands, another command of the number, and nothing to say are none.
    screen.feed(b"\x1b]9;9;/tmp\x07\x1b]9;4\x07\x1b]777;preexec\x07\x1b]777;notify\x07\x1b]9;\x07\x1b]9;  \x07");
    assert_eq!(screen.status().notices(), 2);
    screen.feed(
        b"\x1b]9;42 tests passed\x07\x1b]777;notify;;done\x07\x1b]777;notify;only a title\x07",
    );
    assert_eq!(screen.status().notices(), 5);
    assert_eq!(
        screen.status().notice().map(|notice| notice.body.as_str()),
        Some("only a title")
    );
    // Over its bound it is dropped and the next sequence is read; a title is cut at its own.
    let mut long = b"\x1b]9;".to_vec();
    long.extend(std::iter::repeat_n(b'x', 1025));
    long.extend_from_slice(b"\x07\x1b]777;notify;");
    long.extend(std::iter::repeat_n("\u{e9}".as_bytes(), 200).flatten());
    long.extend_from_slice(b";body\x07");
    screen.feed(&long);
    assert_eq!(screen.status().notices(), 6);
    let title = screen
        .status()
        .notice()
        .and_then(|notice| notice.title.clone())
        .expect("a title");
    assert!(title.len() <= 256 && title.chars().all(|c| c == '\u{e9}'));
}

#[test]
fn the_bell_is_one_that_ends_no_sequence() {
    let bells = |bytes: &[u8]| status_after(bytes).bells();
    assert_eq!(bells(b"ring\x07 twice\x07"), 2);
    assert_eq!(
        bells(b"\x1b]0;a title\x07\x1b]7;file:///x\x07"),
        0,
        "an OSC's end"
    );
    assert_eq!(bells(b"\x1b]0;a title\x1b\\\x07"), 1);
    assert_eq!(
        bells(b"\x1b\x07(B\x1b[1\x07m"),
        2,
        "the parser executes it inside an escape"
    );
    assert_eq!(
        bells(b"\x1bP1$q\x07\x1b\\\x1b_G\x07\x1b\\\x1bX\x07\x1b\\"),
        0,
        "in a string"
    );
    assert_eq!(bells(b"\xe6\x97\x07"), 1, "a character cut by a bell");
    assert_eq!(bells(b"\x1b]9;hi\x07"), 0);
}

#[test]
fn a_command_runs_between_the_marks_that_start_and_end_it() {
    let mut screen = screen(80, 24);
    screen.feed(b"\x1b]133;A;bt_block=1\x07\x1b]133;B\x07");
    assert!(!screen.status().running());
    screen.feed(b"\x1b]133;C\x07output");
    assert!(screen.status().running());
    screen.feed(b"\x1b]133;D;3;bt_block=1\x07");
    let status = screen.status();
    assert_eq!(
        (status.running(), status.ended(), status.exit()),
        (false, 1, Some(3))
    );
    screen.feed(b"\x1b]133;A;bt_block=2\x07\x1b]133;C\x07\x1b]133;D;bt_block=2\x07");
    let status = screen.status();
    assert_eq!(
        (status.ended(), status.exit()),
        (2, None),
        "no code, no exit"
    );
    // A prompt that finds a command still open closes it.
    screen.feed(b"\x1b]133;C\x07\x1b]133;A;bt_block=3\x07");
    let status = screen.status();
    assert_eq!(
        (status.running(), status.ended(), status.exit()),
        (false, 3, None)
    );
    screen.feed(b"\x1b]133;A;bt_block=4\x07");
    assert_eq!(screen.status().ended(), 3, "nothing was running");
}

#[test]
fn a_prompt_and_the_end_of_a_command_end_the_programs_that_were_there_not_their_results() {
    let mut screen = screen(80, 24);
    screen.feed(
        b"\x1b]7501;state=working:id=a\x07\x1b]7501;state=blocked:id=b\x07\x1b]7501;state=idle:id=c\x07\
          \x1b]7501;state=done:id=d\x07\x1b]7501;state=error:id=e\x07",
    );
    screen.feed(b"\x1b]133;A;bt_block=1\x07");
    let ids: Vec<&str> = screen
        .status()
        .records()
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ids, ["d", "e"]);
    screen.feed(b"\x1b]7501;state=working\x07\x1b]133;D;0;bt_block=1\x07");
    let ids: Vec<&str> = screen
        .status()
        .records()
        .iter()
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ids, ["d", "e"], "the end of the command took it");
}

#[test]
fn the_marks_of_another_shell_do_not_end_what_this_terminal_started() {
    let mut screen = screen(80, 24);
    screen.feed(b"\x1b]133;A;bt_block=1\x07\x1b]133;C\x07\x1b]7501;state=working\x07");
    // A shell behind ssh with bateri's integration, and one with its own.
    screen.feed(
        b"\x1b]133;A;bt_remote=1.2.3\x07\x1b]133;D;0;bt_remote=1.2.3\x07\x1b]133;A\x07\x1b]133;D;0\x07",
    );
    let status = screen.status();
    assert!(status.running());
    assert_eq!(status.ended(), 0);
    assert_eq!(state_of(status, ""), Some(State::Working));
    // A terminal whose shell never said who it is takes every mark as its own.
    let status = status_after(b"\x1b]133;C\x07\x1b]7501;state=working\x07\x1b]133;D;0\x07");
    assert_eq!(
        (status.running(), status.ended(), status.exit()),
        (false, 1, Some(0))
    );
    assert!(status.records().is_empty());
}

#[test]
fn a_full_reset_takes_the_records_and_not_the_counters() {
    let mut screen = fed(
        80,
        24,
        b"\x07\x1b]9;hi\x07\x1b]133;C\x07\x1b]7501;state=done\x07",
    );
    screen.feed(b"\x1bc");
    let status = screen.status();
    assert!(status.records().is_empty());
    assert_eq!(
        (status.bells(), status.notices(), status.running()),
        (1, 1, true)
    );
}

#[test]
fn the_end_of_a_command_that_was_not_running_is_no_end_of_a_command() {
    let mut screen = screen(80, 24);
    // A shell that says `D` at each prompt, the first and the one after an empty line, ends none.
    screen.feed(b"\x1b]133;D;0\x07\x1b]133;A\x07\x1b]133;D;0\x07\x1b]133;A\x07");
    let status = screen.status();
    assert_eq!(
        (status.running(), status.ended(), status.exit()),
        (false, 0, None)
    );
    // What a prompt takes is still taken.
    screen.feed(b"\x1b]7501;state=working\x07\x1b]133;D;0\x07");
    assert!(screen.status().records().is_empty());
    screen.feed(b"\x1b]133;C\x07\x1b]133;D;2\x07");
    let status = screen.status();
    assert_eq!(
        (status.running(), status.ended(), status.exit()),
        (false, 1, Some(2))
    );
}

#[test]
fn what_is_not_known_is_not_an_empty_list_until_a_program_reports() {
    let mut screen = screen(80, 24);
    assert!(
        screen.status().known(),
        "a screen that read the stream from its start knows"
    );
    screen.status_unknown();
    assert!(!screen.status().known());
    let changes = screen.status().changes();
    screen.status_unknown();
    assert_eq!(screen.status().changes(), changes, "nothing changed");
    screen.feed(b"plain text \x1b]7501;?\x07");
    assert!(!screen.status().known(), "a question is no report");
    screen.feed(b"\x1b]7501;state=idle\x07");
    assert!(screen.status().known());
    screen.status_unknown();
    screen.feed(b"\x1bc");
    assert!(screen.status().known(), "a reset leaves nothing to doubt");
}

#[test]
fn changes_move_with_what_the_status_says_and_only_then() {
    let mut screen = screen(80, 24);
    let mut last = screen.status().changes();
    let mut moved = |screen: &Screen, bytes: &str| {
        let now = screen.status().changes();
        let moved = now != last;
        last = now;
        assert!(moved, "{bytes:?}");
    };
    for bytes in [
        "\x07",
        "\x1b]9;hi\x07",
        "\x1b]7501;state=working\x07",
        "\x1b]133;C\x07",
        "\x1b]133;D;0\x07",
    ] {
        screen.feed(bytes.as_bytes());
        moved(&screen, bytes);
    }
    for quiet in [
        "plain text\r\n",
        "\x1b]0;title\x07",
        "\x1b[1;31mred\x1b[0m",
        "\x1b]7;file:///x\x07",
    ] {
        screen.feed(quiet.as_bytes());
        assert_eq!(screen.status().changes(), last, "{quiet:?}");
    }
}

#[test]
fn an_image_leaves_the_status_as_it_was_and_tells_none_of_it() {
    let mut stream = SHELL.to_vec();
    stream.extend_from_slice(
        b"\x07\x1b]9;hello\x07\x1b]7501;state=blocked:app=claude:msg=QWxsb3cgZWRpdD8=\x07\x1b]777;notify;t;b\x07\
          \x1b]133;C\x07",
    );
    let mut screen = fed(80, 24, &stream);
    let before = screen.status().clone();
    assert_eq!(before.bells(), 1);
    assert_eq!(before.ended(), 1, "the shell's one command ended before");
    for _ in 0..2 {
        let image = screen.image();
        assert_eq!(
            *screen.status(),
            before,
            "the rebuild counted nothing again"
        );
        for what in [&b"7501"[..], b"]9;", b"]777;", b"kablo", b"\x07\x1b]133;C"] {
            let told = image.windows(what.len()).any(|window| window == what);
            assert_eq!(told, what.starts_with(b"\x07"), "{:?}", lossy(what));
        }
    }
}

/// What the screen before this one left of the shell's marks, written by the relay that came
/// before the status: the marks of `SHELL` that last, as sequences, and nothing after them.
const LEFT_BEFORE_THE_STATUS: &[u8] = b"\x1b]133;A;bt_block=1\x07\x1b]133;B\x07\x1b]8133;e\x07\
\x1b]133;C\x07\x1b]133;D;0;bt_block=1\x07\x1b]133;A;bt_block=2\x07\x1b]7;file:///Users/me/src\x07\
\x1b]8133;b;bWFpbg==\x07\x1b]133;B\x07\x1b]8133;w\x07";

#[test]
fn the_status_is_left_after_the_marks_in_sequences_an_old_reader_passes_over() {
    let mut before = fed(40, 8, SHELL);
    before.feed(b"\x1b]7501;state=working\x07\x1b]9;hi\x07");
    let left = before.marks_left();
    assert!(
        left.starts_with(LEFT_BEFORE_THE_STATUS),
        "{:?}",
        lossy(&left)
    );
    let rest = left.get(LEFT_BEFORE_THE_STATUS.len()..).expect("the rest");
    assert!(!rest.is_empty());
    // All of it is sequences of one name that is none of the three the marks' reader keeps.
    let mut sequences = 0;
    for sequence in rest.split_inclusive(|&byte| byte == 0x07) {
        assert!(sequence.starts_with(b"\x1b]kablo;") && sequence.ends_with(b"\x07"));
        assert!(
            sequence
                .iter()
                .all(|&byte| byte == 0x1b || (0x20..0x7f).contains(&byte) || byte == 0x07)
        );
        sequences += 1;
    }
    assert_eq!(sequences, 2, "a record and the rest");
    // The marks come out of the whole as they come out of the part an old reader takes.
    let (mut old, mut new) = (screen(40, 8), screen(40, 8));
    old.take_marks(LEFT_BEFORE_THE_STATUS, b"");
    new.take_marks(&left, b"");
    assert_eq!(marks_of(&old.tail), marks_of(&new.tail));
}

#[test]
fn a_relay_that_kept_no_status_leaves_records_nobody_knows() {
    let mut next = screen(40, 8);
    next.feed(b"\x1b]7501;state=idle\x07");
    assert!(next.status().known());
    next.take_marks(LEFT_BEFORE_THE_STATUS, b"\x1b]133;D;0;bt_block=2\x07");
    assert!(!next.status().known(), "not an empty list");
    assert!(next.status().records().is_empty());
    assert_eq!(
        marks_of(&next.tail).first().map(String::as_str),
        Some("133;A;bt_block=1"),
        "the marks are taken as ever"
    );
    next.feed(b"\x1b]7501;state=working\x07");
    assert!(next.status().known());
}

#[test]
fn the_status_a_relay_left_is_the_status_of_the_one_that_takes_its_place() {
    let mut before = fed(
        80,
        24,
        b"\x1b]133;A;bt_block=1\x07\x1b]133;C\x07\x1b]7501;state=working:app=claude:title=UmVmYWN0b3I=\x07\
          \x1b]7501;state=blocked:id=sub:kind=question:msg=QWxsb3cgZWRpdD8=\x07\x1b]7501;state=working:app=claude\x07\
          \x07\x07\x1b]9;hello\x07\x1b]777;notify;CI;all green\x07 more\r\n",
    );
    let left = before.marks_left();
    // The next one has read the part of the stream the ring still holds, which holds none of
    // the reports; the stream after them is what `since` says.
    let mut next = screen(80, 24);
    next.feed(b"more\r\n");
    next.take_marks(&left, b"");
    same_status(next.status(), before.status());
    assert_eq!(
        next.status().records(),
        before.status().records(),
        "numbers and all"
    );
    assert_eq!(
        next.status().records().effective_app("sub"),
        Some("claude"),
        "the root's name reaches the one under it"
    );
    assert!(next.status().changes() > 0);
    // And what came after goes on from there.
    next.take_marks(
        &left,
        b"\x07\x1b]7501;state=done\x07\x1b]9;again\x07\x1b]133;D;5;bt_block=1\x07",
    );
    let status = next.status();
    assert_eq!(
        (
            status.bells(),
            status.notices(),
            status.ended(),
            status.exit()
        ),
        (3, 3, 1, Some(5))
    );
    assert!(!status.running());
    assert_eq!(state_of(status, ""), Some(State::Done));
    assert_eq!(
        state_of(status, "sub"),
        None,
        "the end of the command took what was live"
    );
    // A relay that did not know hands on what it did not know.
    before.status_unknown();
    let mut after = screen(80, 24);
    after.take_marks(&before.marks_left(), b"");
    assert!(!after.status().known());
    assert_eq!(
        after.status().records().len(),
        0,
        "what was kept when it stopped knowing is not kept: a report that makes the records known \
         again does not bring back what the part it did not read may have taken away"
    );
    after.feed(b"\x1b]7501;state=idle:id=x\x07");
    assert!(after.status().known());
    assert_eq!(after.status().records().len(), 1);
}

#[test]
fn a_program_cannot_hand_over_a_status_of_its_own_in_its_stream() {
    let status = status_after(
        b"\x1b]kablo;s;known=0;bells=99;running=1\x07\x1b]kablo;r;99;99;state=idle\x07",
    );
    assert_eq!(
        (status.known(), status.bells(), status.running()),
        (true, 0, false)
    );
    assert!(status.records().is_empty());
    // A stranger's, or a later version's, in a relay's note is skipped, not taken for ours.
    let mut next = screen(80, 24);
    next.take_marks(
        b"\x1b]kablo;x;whatever\x07\x1b]kablo;s;bells=2;future=1;exit=oops\x07\x1b]kablo;r;nope\x07",
        b"",
    );
    assert_eq!(next.status().bells(), 2);
    assert!(next.status().records().is_empty());
}

#[test]
fn a_titles_limit_is_the_protocols() {
    let long = "QUFB".repeat(MAX_TITLE / 3 + 2);
    assert!(
        status_after(format!("\x1b]7501;state=idle:title={long}\x07").as_bytes())
            .records()
            .is_empty()
    );
}

/// A program on the alternate screen that named the window, set modes and scrolled rows off
/// the primary screen before it, and the shell's marks around it.
const LONG_RUNNING: &[u8] = b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\n\
\x1b]133;A;bt_block=1\x07$ \x1b]133;B\x07edit\r\n\x1b]7;file:///work\x07\x1b]133;C\x07\
\x1b]2;the editor\x07\x1b[?1049h\x1b[2J\x1b[H\x1b[?1h\x1b[?2004h\x1b[?1006h\x1b[?1002h\x1b[>1u\
\x1b[2;4r\x1b[3;5H\x1b[1;32mgreen\x1b[0m";

/// What a status says, without the count of how many times it changed: a screen built anew
/// counts from its own start.
fn said(status: &Status) -> (bool, u64, u64, bool, u64, Option<i32>) {
    (
        status.known(),
        status.bells(),
        status.notices(),
        status.running(),
        status.ended(),
        status.exit(),
    )
}

/// The screen that takes the place of `before`, which stood where `stream` ends, the way a relay
/// that takes over makes it: from what `before` left, with the marks the stream before it tells
/// and then the ones `before` left.
fn taking_over(stream: &[u8]) -> Screen {
    let before = fed(20, 5, stream);
    let marks = before.marks_left();
    let mut after = Screen::after(&before.leave(), HISTORY);
    let mut read = MarksRead::default();
    read.feed(stream);
    after.marks_before(read);
    after.take_marks(&marks, b"");
    after
}

#[test]
fn a_screen_that_comes_after_one_that_left_is_the_screen_it_left() {
    let mut after = taking_over(LONG_RUNNING);
    let mut whole = fed(20, 5, LONG_RUNNING);
    assert!(after.term.mode().contains(TermMode::ALT_SCREEN));
    assert_eq!(after.title().as_deref(), Some("the editor"));
    assert_eq!(said(after.status()), said(whole.status()));
    assert_same_bytes(&after.image(), &whole.image());
}

#[test]
fn the_stream_goes_on_after_what_a_screen_left_as_if_nothing_had_come_between() {
    let more = b"\x1b[?1049l\x1b]133;D;0;bt_block=1\x07back\r\n\x1b]2;the shell\x07";
    let mut after = taking_over(LONG_RUNNING);
    after.feed(more);
    let mut whole = fed(20, 5, LONG_RUNNING);
    whole.feed(more);
    assert_same_bytes(&after.image(), &whole.image());
    assert_eq!(said(after.status()), said(whole.status()));
}

#[test]
fn what_a_screen_left_ends_with_the_sequence_the_stream_stopped_in() {
    let (cut, rest): (&[u8], &[u8]) = (b"plain\r\n\x1b[1;3", b"1mred\x1b[0m\r\n");
    let mut after = taking_over(cut);
    after.feed(rest);
    let mut whole = fed(20, 5, cut);
    whole.feed(rest);
    assert_same_bytes(&after.image(), &whole.image());
}

#[test]
fn what_a_screen_leaves_has_none_of_the_shells_marks_and_not_the_line_being_typed() {
    let before = fed(
        20,
        5,
        b"\x1b]133;A;bt_block=1\x07$ \x1b]8133;u;dHlwZWQ=\x07\x1b]7;file:///work\x07",
    );
    let left = before.leave();
    for mark in [&b"\x1b]133;"[..], b"\x1b]8133;", b"\x1b]7;", b"dHlwZWQ="] {
        assert!(
            !left.bytes.windows(mark.len()).any(|w| w == mark),
            "{:?} in {:?}",
            lossy(mark),
            lossy(&left.bytes)
        );
    }
    assert_eq!((left.columns, left.rows, left.forgetting), (20, 5, false));
}

#[test]
fn a_forget_that_waited_for_the_primary_screen_still_waits_in_the_screen_that_comes_after() {
    let stream = b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven\r\n\x1b[?1049h";
    let mut before = fed(20, 5, stream);
    before.forget_history();
    let left = before.leave();
    assert!(left.forgetting);
    let mut after = Screen::after(&left, HISTORY);
    after.feed(b"\x1b[?1049l");
    let mut whole = fed(20, 5, stream);
    whole.forget_history();
    whole.feed(b"\x1b[?1049l");
    assert_eq!(after.text(HISTORY, false), whole.text(HISTORY, false));
    assert_same_bytes(&after.image(), &whole.image());
}

#[test]
fn the_line_being_typed_comes_from_the_stream_before_a_screen_that_came_after_another() {
    // The line is the newest thing the shell said: the state of its prompt.
    let typing: &[u8] =
        b"\x1b]7;file:///work\x07\x1b]133;A;bt_block=1\x07$ \x1b]133;B\x07\x1b]8133;u;dHlwZWQ=\x07";
    let mut whole = fed(20, 5, typing);
    let image = whole.image();
    let told: &[u8] = b"\x1b]8133;u;dHlwZWQ=\x07";
    assert!(image.windows(told.len()).any(|w| w == told));
    assert_same_bytes(&taking_over(typing).image(), &image);
    // A line that was finished since is not the state of the prompt any more, and is not told
    // as one: only the newest thing the shell said is carried besides what was left.
    let finished = [typing, b"\x1b]8133;e\x07"].concat();
    let image = taking_over(&finished).image();
    assert!(!image.windows(told.len()).any(|w| w == told));
    assert!(image.windows(9).any(|w| w == b"\x1b]8133;e\x07"));
}

#[test]
fn a_resume_report_waits_in_the_outbox_whatever_the_screen_does() {
    let mut screen = Screen::new(20, 4, 100);
    let report = b"\x1b]7577;pid=1:time=2:clear=1:mac=ab\x1b\\";
    // Split anywhere, ended by either terminator; a reset, an erase and the alternate
    // screen leave it alone.
    for byte in report {
        screen.feed(std::slice::from_ref(byte));
    }
    screen.feed(b"\x1bc\x1b[?1049h\x1b[2J\x1b[3J\x1b]7577;second\x07\x1b]7501;x\x07");
    let got: Vec<Vec<u8>> = screen.take_reports().into();
    assert_eq!(
        got,
        [b"pid=1:time=2:clear=1:mac=ab".to_vec(), b"second".to_vec()]
    );
    assert!(screen.take_reports().is_empty());
}

#[test]
fn a_resume_report_outlives_an_image_and_one_that_is_too_long_is_not_one() {
    let mut screen = Screen::new(20, 4, 100);
    screen.feed(b"\x1b]7577;kept\x07\x1b]7577;half");
    screen.image();
    screen.feed(b" done\x07");
    let got: Vec<Vec<u8>> = screen.take_reports().into();
    assert_eq!(got, [b"kept".to_vec(), b"half done".to_vec()]);

    // The whole sequence, `ESC ] 7577 ;` and the two bytes of the longer terminator included.
    let most = 16 * 1024 - b"\x1b]7577;\x1b\\".len();
    for (length, taken) in [(most, 1), (most + 1, 0)] {
        let mut sequence = b"\x1b]7577;".to_vec();
        sequence.extend(std::iter::repeat_n(b'a', length));
        sequence.extend_from_slice(b"\x1b\\");
        screen.feed(&sequence);
        assert_eq!(screen.take_reports().len(), taken, "{length}");
    }

    for i in 0..tail::REPORTS_KEPT + 1 {
        screen.feed(format!("\x1b]7577;{i}\x07").as_bytes());
    }
    let got: Vec<Vec<u8>> = screen.take_reports().into();
    assert_eq!(got.len(), tail::REPORTS_KEPT);
    assert_eq!(
        got.first().map(Vec::as_slice),
        Some(&b"1"[..]),
        "the oldest went"
    );
}

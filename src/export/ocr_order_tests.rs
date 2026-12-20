//! Tests for `order.rs`: real PP-v6 small boxes (s63, 150 dpi, 1240 px wide) of test pages p4 and p5.
use super::*;

/// p4: invoice with table, boxes in the order rstx dumped them.
const P4: &[(f32, f32, f32, f32, &str)] = &[
    (133., 142., 559., 190., "INVOICE No. 2026-0417"),
    (133., 208., 724., 248., "Bluewater Supplies Ltd., 12 Dock Road, Portsmouth PO1 3AX"),
    (133., 240., 628., 279., "VAT ID: GB 123 4567 89 Order ref: PO-88120-O1"),
    (131., 272., 848., 317., "Date: 03/04/2026 Due: 03/05/2026 Contact: sales@bluewater.example"),
    (130., 366., 181., 403., "Qty"),
    (203., 367., 333., 402., "Description"),
    (741., 369., 805., 413., "Unit"),
    (130., 426., 155., 458., "2"),
    (204., 426., 442., 464., "Cradle stand, adjustable"),
    (737., 430., 795., 477., "pcs"),
    (128., 487., 163., 518., "10"),
    (202., 485., 419., 524., "Cotton gloves, size M"),
    (737., 490., 796., 535., "pair"),
    (126., 547., 151., 579., "1"),
    (200., 545., 391., 583., "Bone folder, 15 cm"),
    (736., 553., 791., 594., "pcs"),
    (126., 607., 151., 637., "4"),
    (200., 605., 408., 645., "Test card, grey scale"),
    (736., 613., 791., 655., "pcs"),
    (124., 666., 149., 697., "1"),
    (198., 665., 432., 706., "LED lamp set (2 lamps)"),
    (737., 672., 787., 713., "set"),
    (198., 724., 291., 763., "Subtotal"),
    (196., 784., 299., 824., "VAT 20%"),
    (197., 843., 397., 886., "Amount due (EUR)"),
    (926., 373., 997., 414., "Price"),
    (913., 434., 994., 472., "184.00"),
    (933., 492., 997., 535., "2.35"),
    (933., 552., 995., 595., "6.90"),
    (920., 613., 993., 654., "12.75"),
    (909., 672., 992., 714., "139.99"),
    (1079., 376., 1146., 416., "Total"),
    (1063., 436., 1146., 474., "368.00"),
    (1074., 496., 1144., 536., "23.50"),
    (1084., 557., 1144., 596., "6.90"),
    (1073., 617., 1141., 654., "51.00"),
    (1062., 678., 1139., 712., "139.99"),
    (1061., 739., 1139., 772., "589.39"),
    (1060., 795., 1141., 836., "117.88"),
    (1058., 856., 1138., 894., "707.27"),
    (122., 948., 929., 992., "Payment to IBAN GB29 NWBK 6016 1331 9268 19, reference 2026-0417-0110."),
    (121., 1015., 1094., 1064., "Goods remain the property of the seller until paid in full. Please report damage within 7 days of delivery."),
];

/// p5: two columns, perspective, boxes as dumped.
const P5: &[(f32, f32, f32, f32, &str)] = &[
    (110., 141., 649., 203., "Reading Notes from the Field"),
    (638., 210., 1107., 250., "On Thursday the second batch arrived: 126 pages of a"),
    (112., 219., 534., 259., "The reading room was nearly empty on Tuesday,"),
    (636., 237., 1092., 280., "parish register from 1887. The paper was brittle and"),
    (112., 247., 540., 288., "which gave the team time to test the new scanner"),
    (639., 268., 1090., 307., "the ink had turned brown, so the lamps were moved"),
    (112., 276., 523., 316., "settings. By noon the first forty pages had been"),
    (638., 295., 1096., 337., "further away and the exposure was increased by half"),
    (111., 301., 552., 347., "captured and checked, and only three needed to be"),
    (638., 333., 706., 366., "a stop."),
    (110., 337., 203., 377., "repeated."),
    (638., 368., 1096., 407., "Totals for the week: 412 pages scanned, 19 repeated,"),
    (144., 376., 554., 415., "\"A good scan is one that nobody notices,\" said"),
    (639., 402., 748., 437., "0 damaged."),
    (142., 404., 571., 444., "the senior archivist, \"because the reader sees the"),
    (140., 435., 388., 474., "page and not the machine.\""),
    (639., 452., 931., 488., "Next visit: 24 June 2026, 09:30."),
    (112., 483., 556., 523., "Later the group compared well-known open-source"),
    (112., 511., 555., 551., "engines on a small set of state-of-the-art test pages."),
    (113., 542., 512., 578., "Results differed mostly on pages with stamps,"),
    (112., 569., 539., 607., "handwriting in the margin and low-contrast print."),
];

const PAGE_W: f32 = 1240.0;

fn lines_of(p: &[(f32, f32, f32, f32, &str)]) -> Vec<Line> {
    p.iter().map(|&(x0, y0, x1, y1, _)| Line { x0, y0, x1, y1 }).collect()
}

fn texts(p: &[(f32, f32, f32, f32, &'static str)], ord: &[usize]) -> Vec<&'static str> {
    ord.iter().map(|&i| p[i].4).collect()
}

#[test]
fn p5_left_column_then_right() {
    let ord = reading_order(&lines_of(P5), PAGE_W);
    let mut want: Vec<usize> = (0..P5.len()).filter(|&i| P5[i].0 < 600.0).collect();
    want.sort_by(|&a, &b| P5[a].1.total_cmp(&P5[b].1));
    let mut right: Vec<usize> = (0..P5.len()).filter(|&i| P5[i].0 >= 600.0).collect();
    right.sort_by(|&a, &b| P5[a].1.total_cmp(&P5[b].1));
    want.extend(right);
    assert_eq!(ord, want);
    assert_eq!(P5[ord[0]].4, "Reading Notes from the Field");
    assert_eq!(P5[ord[13]].4, "On Thursday the second batch arrived: 126 pages of a");
}

#[test]
fn p4_table_rows_left_to_right() {
    let ord = reading_order(&lines_of(P4), PAGE_W);
    let want = [
        "INVOICE No. 2026-0417",
        "Bluewater Supplies Ltd., 12 Dock Road, Portsmouth PO1 3AX",
        "VAT ID: GB 123 4567 89 Order ref: PO-88120-O1",
        "Date: 03/04/2026 Due: 03/05/2026 Contact: sales@bluewater.example",
        "Qty", "Description", "Unit", "Price", "Total",
        "2", "Cradle stand, adjustable", "pcs", "184.00", "368.00",
        "10", "Cotton gloves, size M", "pair", "2.35", "23.50",
        "1", "Bone folder, 15 cm", "pcs", "6.90", "6.90",
        "4", "Test card, grey scale", "pcs", "12.75", "51.00",
        "1", "LED lamp set (2 lamps)", "set", "139.99", "139.99",
        "Subtotal", "589.39",
        "VAT 20%", "117.88",
        "Amount due (EUR)", "707.27",
        "Payment to IBAN GB29 NWBK 6016 1331 9268 19, reference 2026-0417-0110.",
        "Goods remain the property of the seller until paid in full. Please report damage within 7 days of delivery.",
    ];
    assert_eq!(texts(P4, &ord), want);
}

fn l(x0: f32, y0: f32, x1: f32, y1: f32) -> Line {
    Line { x0, y0, x1, y1 }
}

#[test]
fn single_column_is_top_to_bottom() {
    let v = vec![l(10., 50., 90., 60.), l(10., 10., 90., 20.), l(10., 30., 85., 40.)];
    assert_eq!(reading_order(&v, 100.), vec![1, 2, 0]);
}

#[test]
fn ragged_single_column_has_no_gutter() {
    let v: Vec<Line> = (0..10).map(|k| l(10., 10. * k as f32, 60. + 3. * (k % 4) as f32, 8. + 10. * k as f32)).collect();
    assert_eq!(reading_order(&v, 100.), (0..10).collect::<Vec<_>>());
}

#[test]
fn two_columns_with_wide_title_and_heading() {
    // line height 9, pitch 10; text lines are 40 wide: aspect 4.4 is too low, so make the page 1000 wide below
    let mut v = vec![l(50., 0., 950., 9.)]; // 0 title
    for k in 0..3 {
        v.push(l(50., 20. + 10. * k as f32, 450., 29. + 10. * k as f32)); // 1,3,5 left
        v.push(l(550., 21. + 10. * k as f32, 950., 30. + 10. * k as f32)); // 2,4,6 right
    }
    v.push(l(50., 60., 950., 69.)); // 7 heading across
    for k in 0..3 {
        v.push(l(50., 80. + 10. * k as f32, 450., 89. + 10. * k as f32)); // 8,10,12 left
        v.push(l(550., 81. + 10. * k as f32, 950., 90. + 10. * k as f32)); // 9,11,13 right
    }
    assert_eq!(reading_order(&v, 1000.), vec![0, 1, 3, 5, 2, 4, 6, 7, 8, 10, 12, 9, 11, 13]);
}

#[test]
fn blank_band_across_columns_splits_bands() {
    // two columns, a blank band of 3 lines in both, no heading: top block first, then bottom block
    let mut v = Vec::new();
    for k in 0..3 {
        v.push(l(50., 10. * k as f32, 450., 9. + 10. * k as f32)); // 0,2,4 left top
        v.push(l(550., 10. * k as f32, 950., 9. + 10. * k as f32)); // 1,3,5 right top
    }
    for k in 0..3 {
        v.push(l(50., 60. + 10. * k as f32, 450., 69. + 10. * k as f32)); // 6,8,10 left bottom
        v.push(l(550., 60. + 10. * k as f32, 950., 69. + 10. * k as f32)); // 7,9,11 right bottom
    }
    assert_eq!(reading_order(&v, 1000.), vec![0, 2, 4, 1, 3, 5, 6, 8, 10, 7, 9, 11]);
}

#[test]
fn short_cells_are_not_columns() {
    // 3 rows x 2 cells, cells aspect 2: stays rows
    let v = vec![
        l(5., 10., 25., 20.), l(70., 11., 90., 21.),
        l(5., 30., 25., 40.), l(70., 31., 90., 41.),
        l(5., 50., 25., 60.), l(70., 51., 90., 61.),
    ];
    assert_eq!(reading_order(&v, 100.), vec![0, 1, 2, 3, 4, 5]);
}

#[test]
fn row_cells_sorted_by_x_not_by_centre_height() {
    let v = vec![l(80., 10., 95., 30.), l(5., 14., 20., 34.)];
    assert_eq!(reading_order(&v, 100.), vec![1, 0]);
}

#[test]
fn empty() {
    assert!(reading_order(&[], 100.).is_empty());
}

#[test]
fn short_table_with_row_numbers_and_amounts_is_rows() {
    // laws page 8: 3 x 3 table (number | goods | amount), boxes measured on the page image (1025 px wide)
    let v = vec![
        l(153., 104., 162., 120.), l(153., 186., 162., 202.), l(153., 219., 162., 235.),
        l(247., 104., 643., 120.), l(247., 120., 576., 137.), l(247., 137., 617., 153.), l(247., 153., 624., 169.), l(247., 169., 368., 185.),
        l(247., 186., 625., 202.), l(247., 202., 523., 218.),
        l(247., 219., 625., 235.), l(247., 235., 495., 251.),
        l(666., 104., 776., 120.), l(666., 186., 764., 202.), l(666., 219., 764., 235.),
        l(502., 949., 523., 965.),
    ];
    assert_eq!(
        reading_order(&v, 1025.),
        vec![0, 3, 12, 4, 5, 6, 7, 1, 8, 13, 9, 2, 10, 14, 11, 15]
    );
}

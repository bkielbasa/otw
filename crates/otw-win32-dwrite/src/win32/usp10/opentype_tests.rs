//! OpenType shaping (#794), pinned without a program: each GSUB and GPOS
//! lookup type on small tables built here, Arabic's joining forms, the
//! feature plans, the placements' arithmetic, and what the USP guest
//! (scripts/guests/usp10.c) saw the calls make of OTW's fonts: "سلام"
//! in Tahoma and DejaVu Sans, Carlito's "office" ligature and kerning,
//! DejaVu Sans' acute on its base.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::arabic::{forms, joining, Form, Joining};
use super::opentype::*;
use super::shaping::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

const LATN: u32 = u32::from_le_bytes(*b"latn");

// ── Tables built here ────────────────────────────────────────────────────

fn be(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn words(values: &[u16]) -> Vec<u8> {
    let mut v = Vec::new();
    for &x in values {
        be(&mut v, x);
    }
    v
}

fn cov(glyphs: &[u16]) -> Vec<u8> {
    let mut v = words(&[1, glyphs.len() as u16]);
    v.extend(words(glyphs));
    v
}

/// A GSUB or GPOS table: script `latn` whose default language system
/// has every feature (tag, lookup indices); lookups (type, flag,
/// subtables).
fn table(features: &[(&[u8; 4], &[u16])], lookups: &[(u16, u16, Vec<Vec<u8>>)]) -> Vec<u8> {
    table_of(b"latn", features, lookups)
}

/// `table` with the script `tag` in place of `latn`.
fn table_of(tag: &[u8; 4], features: &[(&[u8; 4], &[u16])], lookups: &[(u16, u16, Vec<Vec<u8>>)]) -> Vec<u8> {
    let n = features.len() as u16;
    let mut langsys = words(&[0, 0xFFFF, n]);
    langsys.extend(words(&(0..n).collect::<Vec<u16>>()));
    let mut script = words(&[4, 0]);
    script.extend(langsys);
    let mut scripts = words(&[1]);
    scripts.extend(tag);
    be(&mut scripts, 8);
    scripts.extend(script);
    let mut list = words(&[n]);
    let mut bodies = Vec::new();
    let mut off = 2 + 6 * features.len();
    for (tag, lookups) in features {
        list.extend(*tag);
        be(&mut list, off as u16);
        let mut f = words(&[0, lookups.len() as u16]);
        f.extend(words(lookups));
        off += f.len();
        bodies.extend(f);
    }
    list.extend(bodies);
    let mut lookup_list = words(&[lookups.len() as u16]);
    let mut bodies = Vec::new();
    let mut off = 2 + 2 * lookups.len();
    for (kind, flag, subtables) in lookups {
        be(&mut lookup_list, off as u16);
        let mut l = words(&[*kind, *flag, subtables.len() as u16]);
        let mut at = 6 + 2 * subtables.len();
        for s in subtables {
            be(&mut l, at as u16);
            at += s.len();
        }
        for s in subtables {
            l.extend(s);
        }
        off += l.len();
        bodies.extend(l);
    }
    lookup_list.extend(bodies);
    let mut t = words(&[1, 0, 10, (10 + scripts.len()) as u16, (10 + scripts.len() + list.len()) as u16]);
    t.extend(scripts);
    t.extend(list);
    t.extend(lookup_list);
    t
}

/// GDEF 1.0 with these glyph classes (ClassDef format 1 from glyph 0).
fn gdef(classes: &[u16]) -> Vec<u8> {
    let mut t = words(&[1, 0, 12, 0, 0, 0]);
    t.extend(words(&[1, 0, classes.len() as u16]));
    t.extend(words(classes));
    t
}

fn single1(glyphs: &[u16], delta: i16) -> Vec<u8> {
    let mut s = words(&[1, 6, delta as u16]);
    s.extend(cov(glyphs));
    s
}

fn single2(pairs: &[(u16, u16)]) -> Vec<u8> {
    let mut s = words(&[2, (6 + 2 * pairs.len()) as u16, pairs.len() as u16]);
    s.extend(words(&pairs.iter().map(|p| p.1).collect::<Vec<u16>>()));
    s.extend(cov(&pairs.iter().map(|p| p.0).collect::<Vec<u16>>()));
    s
}

/// Lookup type 2 or 3 (one covered glyph): its sequence or alternates.
fn sequence(glyph: u16, out: &[u16]) -> Vec<u8> {
    let mut seq = words(&[out.len() as u16]);
    seq.extend(words(out));
    let mut s = words(&[1, (8 + seq.len()) as u16, 1, 8]);
    s.extend(seq);
    s.extend(cov(&[glyph]));
    s
}

fn ligature(first: &[u16], ligs: &[(&[u16], u16)]) -> Vec<u8> {
    // One ligature set, for the first glyph.
    let mut set = words(&[ligs.len() as u16]);
    let mut bodies = Vec::new();
    let mut at = 2 + 2 * ligs.len();
    for (components, glyph) in ligs {
        be(&mut set, at as u16);
        let mut l = words(&[*glyph, components.len() as u16 + 1]);
        l.extend(words(components));
        at += l.len();
        bodies.extend(l);
    }
    set.extend(bodies);
    let mut s = words(&[1, (8 + set.len()) as u16, 1, 8]);
    s.extend(set);
    s.extend(cov(first));
    s
}

/// Chaining context format 3: one coverage per glyph of backtrack
/// (nearest first), input and lookahead; records.
fn chain3(backtrack: &[&[u16]], input: &[&[u16]], lookahead: &[&[u16]], records: &[(u16, u16)]) -> Vec<u8> {
    let header = 2 + 2 + 2 * backtrack.len() + 2 + 2 * input.len() + 2 + 2 * lookahead.len() + 2 + 4 * records.len();
    let mut covs = Vec::new();
    let mut offsets = Vec::new();
    for c in backtrack.iter().chain(input).chain(lookahead) {
        offsets.push((header + covs.len()) as u16);
        covs.extend(cov(c));
    }
    let (b, i) = (backtrack.len(), input.len());
    let mut s = words(&[3, b as u16]);
    s.extend(words(&offsets[..b]));
    be(&mut s, i as u16);
    s.extend(words(&offsets[b..b + i]));
    be(&mut s, lookahead.len() as u16);
    s.extend(words(&offsets[b + i..]));
    be(&mut s, records.len() as u16);
    for &(seq, lookup) in records {
        s.extend(words(&[seq, lookup]));
    }
    s.extend(covs);
    s
}

fn extension(kind: u16, inner: Vec<u8>) -> Vec<u8> {
    let mut s = words(&[1, kind, 0, 8]);
    s.extend(inner);
    s
}

fn anchor(x: i16, y: i16) -> Vec<u8> {
    words(&[1, x as u16, y as u16])
}

/// Mark-to-base or mark-to-mark (one mark class): marks with their
/// anchors, bases with theirs.
fn mark_attach(marks: &[(u16, (i16, i16))], bases: &[(u16, (i16, i16))]) -> Vec<u8> {
    let mut mark_array = words(&[marks.len() as u16]);
    let mut anchors = Vec::new();
    for (k, (_, a)) in marks.iter().enumerate() {
        mark_array.extend(words(&[0, (2 + 4 * marks.len() + 6 * k) as u16]));
        anchors.extend(anchor(a.0, a.1));
    }
    mark_array.extend(anchors);
    let mut base_array = words(&[bases.len() as u16]);
    let mut anchors = Vec::new();
    for (k, (_, a)) in bases.iter().enumerate() {
        be(&mut base_array, (2 + 2 * bases.len() + 6 * k) as u16);
        anchors.extend(anchor(a.0, a.1));
    }
    base_array.extend(anchors);
    let marks_at = 12;
    let bases_at = marks_at + mark_array.len();
    let mark_cov_at = bases_at + base_array.len();
    let mark_cov = cov(&marks.iter().map(|m| m.0).collect::<Vec<u16>>());
    let base_cov_at = mark_cov_at + mark_cov.len();
    let mut s = words(&[1, mark_cov_at as u16, base_cov_at as u16, 1, marks_at as u16, bases_at as u16]);
    s.extend(mark_array);
    s.extend(base_array);
    s.extend(mark_cov);
    s.extend(cov(&bases.iter().map(|b| b.0).collect::<Vec<u16>>()));
    s
}

/// Mark-to-ligature: one mark, one ligature with an anchor per component.
fn mark_lig(mark: (u16, (i16, i16)), lig: u16, components: &[(i16, i16)]) -> Vec<u8> {
    let mut mark_array = words(&[1, 0, 6]);
    mark_array.extend(anchor(mark.1 .0, mark.1 .1));
    let mut attach = words(&[components.len() as u16]);
    for k in 0..components.len() {
        be(&mut attach, (2 + 2 * components.len() + 6 * k) as u16);
    }
    for c in components {
        attach.extend(anchor(c.0, c.1));
    }
    let mut lig_array = words(&[1, 4]);
    lig_array.extend(attach);
    let marks_at = 12;
    let ligs_at = marks_at + mark_array.len();
    let mark_cov_at = ligs_at + lig_array.len();
    let lig_cov_at = mark_cov_at + 6;
    let mut s = words(&[1, mark_cov_at as u16, lig_cov_at as u16, 1, marks_at as u16, ligs_at as u16]);
    s.extend(mark_array);
    s.extend(lig_array);
    s.extend(cov(&[mark.0]));
    s.extend(cov(&[lig]));
    s
}

fn buffer(ids: &[u16], marks: &[u16]) -> Vec<Glyph> {
    ids.iter().enumerate().map(|(i, &id)| Glyph { id, cluster: i, mask: 1, class: if marks.contains(&id) { MARK } else { BASE }, data: i as u32, ..Default::default() }).collect()
}

fn ids(buf: &[Glyph]) -> Vec<u16> {
    buf.iter().map(|g| g.id).collect()
}

fn gsub_run(t: &[u8], gdef_table: &[u8], buf: &mut Vec<Glyph>, lookups: &[(u16, u64, u32)]) {
    Engine::new(Layout::gsub(Some(t)), Gdef(gdef_table)).substitute(buf, lookups);
}

fn gpos_run(t: &[u8], buf: &[Glyph]) -> Vec<Position> {
    let mut pos = vec![Position::default(); buf.len()];
    let lookups: Vec<(u16, u64)> = (0..Layout::gpos(Some(t)).lookups(*b"latn", [0; 4], *b"test").len() as u16).map(|i| (i, 1)).collect();
    Engine::new(Layout::gpos(Some(t)), Gdef::default()).position(buf, &mut pos, &lookups);
    pos
}

// ── The lists, coverage and classes ──────────────────────────────────────

#[test]
fn coverage_and_class_tables_of_both_formats() {
    let c1 = cov(&[3, 7, 9]);
    assert_eq!((coverage(&c1, 7), coverage(&c1, 8), coverage(&c1, 9)), (Some(1), None, Some(2)));
    // Format 2: ranges 10-12 (from 0) and 20-21 (from 3).
    let c2 = words(&[2, 2, 10, 12, 0, 20, 21, 3]);
    assert_eq!((coverage(&c2, 11), coverage(&c2, 21), coverage(&c2, 13)), (Some(1), Some(4), None));
    let k1 = words(&[1, 5, 3, 1, 2, 3]);
    assert_eq!((class_of(&k1, 4), class_of(&k1, 6), class_of(&k1, 8)), (0, 2, 0));
    let k2 = words(&[2, 1, 100, 199, 4]);
    assert_eq!((class_of(&k2, 150), class_of(&k2, 200)), (4, 0));
    // Short or empty tables match nothing.
    assert_eq!(coverage(&[0, 1, 0, 5], 1), None);
    assert_eq!(class_of(&[], 1), 0);
}

#[test]
fn the_lists_name_scripts_features_and_lookups() {
    let t = table(&[(b"liga", &[1]), (b"ccmp", &[0, 1])], &[(1, 0, vec![single1(&[1], 1)]), (1, 0, vec![single1(&[2], 1)])]);
    let l = Layout::gsub(Some(&t));
    assert_eq!(l.scripts(), [*b"latn"]);
    assert_eq!(l.features(*b"latn", [0; 4]), [*b"liga", *b"ccmp"]);
    assert_eq!(l.lookups(*b"latn", *b"dflt", *b"ccmp"), [0, 1]);
    assert!(l.languages(*b"latn").is_empty());
    // A script the font lacks falls back to latn.
    assert_eq!(l.find_script(&[*b"arab"]), Some(*b"latn"));
    assert_eq!(Layout::gsub(None).find_script(&[*b"latn"]), None);
    assert!(l.lookup(2).is_none());
}

// ── GSUB ─────────────────────────────────────────────────────────────────

#[test]
fn single_substitution_by_delta_and_by_list() {
    let t = table(&[(b"test", &[0, 1])], &[(1, 0, vec![single1(&[5, 6], 100)]), (1, 0, vec![single2(&[(9, 8), (105, 7)])])]);
    let mut buf = buffer(&[5, 6, 9, 1], &[]);
    gsub_run(&t, &[], &mut buf, &[(0, 1, 1), (1, 1, 1)]);
    // 5 -> 105 -> 7; 6 -> 106; 9 -> 8.
    assert_eq!(ids(&buf), [7, 106, 8, 1]);
    // A glyph without the feature's mask is left alone.
    let mut buf = buffer(&[5], &[]);
    buf[0].mask = 2;
    gsub_run(&t, &[], &mut buf, &[(0, 1, 1)]);
    assert_eq!(ids(&buf), [5]);
}

#[test]
fn multiple_substitution_keeps_the_cluster() {
    let t = table(&[(b"test", &[0])], &[(2, 0, vec![sequence(4, &[40, 41, 42])])]);
    let mut buf = buffer(&[1, 4, 2], &[]);
    gsub_run(&t, &[], &mut buf, &[(0, 1, 1)]);
    assert_eq!(ids(&buf), [1, 40, 41, 42, 2]);
    assert_eq!(buf.iter().map(|g| g.cluster).collect::<Vec<_>>(), [0, 1, 1, 1, 2]);
}

#[test]
fn alternate_substitution_takes_the_asked_alternate() {
    let t = table(&[(b"salt", &[0])], &[(3, 0, vec![sequence(4, &[40, 41, 42])])]);
    for (alternate, want) in [(1, 40), (3, 42), (4, 4), (0, 4)] {
        let mut buf = buffer(&[4], &[]);
        gsub_run(&t, &[], &mut buf, &[(0, 1, alternate)]);
        assert_eq!(ids(&buf), [want], "alternate {alternate}");
    }
}

#[test]
fn ligatures_join_their_components_and_marks_between_stay() {
    // f f i -> ffi (the longest first), f i -> fi; marks ignored.
    let t = table(&[(b"liga", &[0])], &[(4, 8, vec![ligature(&[10], &[(&[10, 11], 100), (&[11], 101)])])]);
    let mut buf = buffer(&[10, 10, 11, 12], &[]);
    gsub_run(&t, &[], &mut buf, &[(0, 1, 1)]);
    assert_eq!(ids(&buf), [100, 12]);
    assert_eq!(buf[0].cluster, 0);
    assert_eq!(buf[0].class, LIGATURE);
    // A mark between f and i (glyph 50, GDEF class 3) is skipped: it
    // stays after the ligature, in its cluster, a mark of component 1.
    let classes: Vec<u16> = (0..=50).map(|g| if g == 50 { 3 } else { 0 }).collect();
    let mut buf = buffer(&[10, 50, 11, 3], &[50]);
    gsub_run(&t, &gdef(&classes), &mut buf, &[(0, 1, 1)]);
    assert_eq!(ids(&buf), [101, 50, 3]);
    assert_eq!(buf.iter().map(|g| g.cluster).collect::<Vec<_>>(), [0, 0, 3]);
    assert_eq!((buf[1].lig_id, buf[1].component), (buf[0].lig_id, 1));
    // Without IgnoreMarks the mark breaks it.
    let t = table(&[(b"liga", &[0])], &[(4, 0, vec![ligature(&[10], &[(&[11], 101)])])]);
    let mut buf = buffer(&[10, 50, 11], &[50]);
    gsub_run(&t, &gdef(&classes), &mut buf, &[(0, 1, 1)]);
    assert_eq!(ids(&buf), [10, 50, 11]);
}

#[test]
fn chaining_context_substitutes_only_in_its_context() {
    // b -> B (lookup 1) after a and before c.
    let t = table(&[(b"calt", &[0])], &[(6, 0, vec![chain3(&[&[1]], &[&[2]], &[&[3]], &[(0, 1)])]), (1, 0, vec![single2(&[(2, 20)])])]);
    let run = |glyphs: &[u16]| {
        let mut buf = buffer(glyphs, &[]);
        gsub_run(&t, &[], &mut buf, &[(0, 1, 1)]);
        ids(&buf)
    };
    assert_eq!(run(&[1, 2, 3]), [1, 20, 3]);
    assert_eq!(run(&[4, 2, 3]), [4, 2, 3]);
    assert_eq!(run(&[1, 2, 4]), [1, 2, 4]);
    assert_eq!(run(&[2, 3]), [2, 3]);
}

#[test]
fn context_rules_by_glyphs_and_by_classes() {
    // Chaining context format 1: input a b (after x) -> lookup 1 on b.
    let mut rule = words(&[1, 9, 2, 2, 0, 1, 1, 1]);
    let mut set = words(&[1, 4]);
    set.append(&mut rule);
    let mut f1 = words(&[1, (8 + set.len()) as u16, 1, 8]);
    f1.extend(set);
    f1.extend(cov(&[1]));
    // Context format 2 (no chain): class 1 (glyph 1) then class 2 (glyph 2) -> lookup 1 on the second.
    let class_def = words(&[1, 1, 2, 1, 2]);
    let rule2 = words(&[2, 1, 2, 1, 1]);
    let mut set2 = words(&[1, 4]);
    set2.extend(rule2);
    // Header: format, coverage, classdef, set count 2 (class 0: none, class 1: the set).
    let header = 12;
    let mut f2 = words(&[2, (header + set2.len()) as u16, (header + set2.len() + 6) as u16, 2, 0, header as u16]);
    f2.extend(set2);
    f2.extend(cov(&[1]));
    f2.extend(class_def);
    for (kind, sub) in [(6, f1), (5, f2)] {
        let t = table(&[(b"calt", &[0])], &[(kind, 0, vec![sub]), (1, 0, vec![single2(&[(2, 20)])])]);
        let mut buf = buffer(&[9, 1, 2], &[]);
        gsub_run(&t, &[], &mut buf, &[(0, 1, 1)]);
        assert_eq!(ids(&buf), [9, 1, 20], "lookup type {kind}");
        let mut buf = buffer(&[8, 1, 3], &[]);
        gsub_run(&t, &[], &mut buf, &[(0, 1, 1)]);
        assert_eq!(ids(&buf), [8, 1, 3], "lookup type {kind}");
    }
}

#[test]
fn an_extension_lookup_is_its_subtable() {
    // Two subtables, each wrapped (Carlito's kerning is two of them).
    let t = table(&[(b"test", &[0])], &[(7, 0, vec![extension(1, single1(&[5], 1)), extension(1, single1(&[9], 2))])]);
    assert_eq!(Layout::gsub(Some(&t)).lookup(0).map(|l| (l.kind, l.subtables.len())), Some((1, 2)));
    let mut buf = buffer(&[5, 9], &[]);
    gsub_run(&t, &[], &mut buf, &[(0, 1, 1)]);
    assert_eq!(ids(&buf), [6, 11]);
    assert_eq!(alternates(Layout::gsub(Some(&t)), &[0], 5), [6]);
}

// ── Tables that lie (#2473) ──────────────────────────────────────────────

#[test]
fn a_run_does_not_grow_without_end() {
    // Each glyph becomes three hundred of itself, in forty lookups.
    let lookups: Vec<(u16, u16, Vec<Vec<u8>>)> = (0..40).map(|_| (2, 0, vec![sequence(5, &[5; 300])])).collect();
    let t = table(&[(b"test", &[0])], &lookups);
    let mut buf = buffer(&[5, 5], &[]);
    gsub_run(&t, &[], &mut buf, &(0..40).map(|l| (l, 1, 1)).collect::<Vec<_>>());
    assert!((600..=16384).contains(&buf.len()), "{}", buf.len());
}

#[test]
fn lookups_that_name_each_other_end() {
    // A rule with two hundred records of its own lookup: 200^8 of them.
    let records = [(0, 0); 200];
    let t = table(&[(b"test", &[0])], &[(6, 0, vec![chain3(&[], &[&[1]], &[], &records)])]);
    let mut buf = buffer(&[1, 1, 1], &[]);
    gsub_run(&t, &[], &mut buf, &[(0, 1, 1)]);
    assert_eq!(ids(&buf), [1, 1, 1]);
    let t = table(&[(b"test", &[0])], &[(8, 0, vec![chain3(&[], &[&[1]], &[], &records)])]);
    assert_eq!(gpos_run(&t, &buf).len(), 3);
}

#[test]
fn layout_tables_changed_at_random_never_panic() {
    let kern = {
        let mut f1 = words(&[1, 18, 4, 0, 1, 12]);
        f1.extend(words(&[1, 11, (-80i16) as u16]));
        f1.extend(cov(&[10]));
        f1
    };
    let marks = gdef(&[1, 1, 1, 3]);
    let gsub = table(
        &[(b"test", &[0, 1, 2, 3])],
        &[
            (6, 0, vec![chain3(&[&[1]], &[&[2]], &[&[3]], &[(0, 1)])]),
            (1, 0, vec![single2(&[(2, 10)])]),
            (4, 8, vec![ligature(&[10], &[(&[11], 101)])]),
            (2, 0, vec![sequence(3, &[10, 11, 3])]),
        ],
    );
    let gpos = table(&[(b"test", &[0, 1, 2])], &[(2, 0, vec![kern]), (4, 0, vec![mark_attach(&[(50, (1, 2))], &[(10, (300, 400))])]), (7, 0, vec![chain3(&[], &[&[1]], &[], &[(0, 0)])])]);
    let mut seed = 0x2473_0000_5EEDu64;
    let mut random = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for _ in 0..600 {
        let (mut gsub, mut gpos, mut classes) = (gsub.clone(), gpos.clone(), marks.clone());
        for table in [&mut gsub, &mut gpos, &mut classes] {
            for _ in 0..3 {
                let at = random(table.len());
                table[at] = [0, 1, 2, 7, 0x7F, 0x80, 0xFF][random(7)];
            }
        }
        let mut buf = buffer(&[1, 2, 3, 10, 11, 50, 3], &[50]);
        gsub_run(&gsub, &classes, &mut buf, &[(0, 1, 1), (1, 1, 1), (2, 1, 1), (3, 1, 1), (9, 1, 1)]);
        let tables = Tables { gsub: Some(&gsub), gpos: Some(&gpos), gdef: Some(&classes) };
        let positions = position(tables, *b"latn", [0; 4], &[*b"test"], &buf);
        let mut advances = vec![600; buf.len()];
        placements(&positions, &buf, false, &mut advances, (1000.0, 1000.0));
        for layout in [Layout::gsub(Some(&gsub)), Layout::gpos(Some(&gpos))] {
            for script in layout.scripts() {
                layout.features(script, [0; 4]);
            }
        }
    }
}

// ── GPOS ─────────────────────────────────────────────────────────────────

#[test]
fn pair_kerning_by_glyphs_and_by_classes() {
    // Format 1: A V -> -80 on A's advance.
    let mut f1 = words(&[1, 18, 4, 0, 1, 12]);
    f1.extend(words(&[1, 40, (-80i16) as u16]));
    f1.extend(cov(&[3]));
    let t = table(&[(b"test", &[0])], &[(2, 0, vec![f1])]);
    let pos = gpos_run(&t, &buffer(&[3, 40, 3, 41], &[]));
    assert_eq!(pos.iter().map(|p| p.x_advance).collect::<Vec<_>>(), [-80, 0, 0, 0]);
    // Format 2: class 1 (glyphs 3, 4) before class 1 (glyph 40) -> -50.
    let records = words(&[0, 0, 0, (-50i16) as u16]);
    let header = 16 + records.len();
    let c = cov(&[3, 4]);
    let cd1 = words(&[1, 3, 2, 1, 1]);
    let mut f2 = words(&[2, header as u16, 4, 0, (header + c.len()) as u16, (header + c.len() + cd1.len()) as u16, 2, 2]);
    f2.extend(records);
    f2.extend(c);
    f2.extend(cd1);
    f2.extend(words(&[1, 40, 1, 1]));
    let t = table(&[(b"test", &[0])], &[(2, 0, vec![f2])]);
    let pos = gpos_run(&t, &buffer(&[4, 40, 4, 41], &[]));
    assert_eq!(pos.iter().map(|p| p.x_advance).collect::<Vec<_>>(), [-50, 0, 0, 0]);
    // A single adjustment: format 1, every covered glyph.
    let mut single = words(&[1, 8, 2, 30]);
    single.extend(cov(&[7]));
    let t = table(&[(b"test", &[0])], &[(1, 0, vec![single])]);
    assert_eq!(gpos_run(&t, &buffer(&[7], &[]))[0].y_offset, 30);
}

#[test]
fn marks_attach_to_their_base_ligature_component_and_mark() {
    // Base 1 (anchor 500,700), mark 9 (anchor 100,0): offset 400,700.
    let t = table(&[(b"test", &[0])], &[(4, 0, vec![mark_attach(&[(9, (100, 0))], &[(1, (500, 700))])])]);
    let pos = gpos_run(&t, &buffer(&[1, 9], &[9]));
    assert_eq!((pos[1].x_offset, pos[1].y_offset, pos[1].attach), (400, 700, Some(0)));
    // Over another mark it still finds its base.
    let pos = gpos_run(&t, &buffer(&[1, 8, 9], &[8, 9]));
    assert_eq!(pos[2].attach, Some(0));
    // Mark to mark: 9 on 8 (8's anchor 50,900).
    let t = table(&[(b"test", &[0])], &[(6, 0, vec![mark_attach(&[(9, (0, 0))], &[(8, (50, 900))])])]);
    let pos = gpos_run(&t, &buffer(&[1, 8, 9], &[8, 9]));
    assert_eq!((pos[2].x_offset, pos[2].y_offset, pos[2].attach), (50, 900, Some(1)));
    // Mark to ligature: a mark of component 1 takes its anchor, one
    // after the ligature the last component's.
    let t = table(&[(b"test", &[0])], &[(5, 0, vec![mark_lig((9, (0, 0)), 100, &[(100, 500), (600, 500)])])]);
    let mut buf = buffer(&[100, 9], &[9]);
    buf[0].class = LIGATURE;
    assert_eq!(gpos_run(&t, &buf)[1].x_offset, 600);
    buf[0].lig_id = 4;
    buf[1].lig_id = 4;
    buf[1].component = 1;
    assert_eq!(gpos_run(&t, &buf)[1].x_offset, 100);
}

#[test]
fn placements_put_marks_on_their_anchors_in_either_direction() {
    // Base advance 10, mark advance 3 (made 0), the mark's anchor 4 to
    // the right of the base's origin and 2 up; scale 1.
    let buf = buffer(&[1, 9], &[9]);
    let positions = [Position::default(), Position { x_offset: 4, y_offset: 2, attach: Some(0), ..Default::default() }];
    let mut advances = vec![10, 3];
    let offsets = placements(&positions, &buf, false, &mut advances, (1.0, 1.0));
    assert_eq!(advances, [10, 0]);
    assert_eq!(offsets, [(0, 0), (-6, 2)]);
    // Right to left: the mark is drawn first (left), the base after it.
    let mut advances = vec![3, 10];
    let offsets = placements(&positions, &buf, true, &mut advances, (1.0, 1.0));
    assert_eq!(advances, [0, 10]);
    assert_eq!(offsets, [(4, 2), (0, 0)]);
    // Kerning grows an advance; scale rounds.
    let kern = [Position { x_advance: -3, ..Default::default() }, Position::default()];
    let mut advances = vec![10, 10];
    placements(&kern, &buffer(&[1, 2], &[]), false, &mut advances, (2.0, 2.0));
    assert_eq!(advances, [4, 10]);
}

#[test]
fn offsets_become_exttextouts_pairs() {
    // A mark 6 left and 2 up of its pen (after a base of 10).
    let (start, dx) = offset_dx(&[10, 0], &[(0, 0), (-6, 2)], 1);
    assert_eq!(start, (0, 0));
    assert_eq!(dx, [4, 2, 6, -2]);
    // The first glyph's offset moves the origin (y down).
    let (start, _) = offset_dx(&[0, 10], &[(4, 2), (0, 0)], 1);
    assert_eq!(start, (4, -2));
}

// ── Arabic and the plans ─────────────────────────────────────────────────

fn w(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn arabic_letters_take_their_forms_from_their_neighbours() {
    assert_eq!((joining(0x0633), joining(0x0627), joining(0x0621), joining(0x064E), joining(0x0640)), (Joining::D, Joining::R, Joining::U, Joining::T, Joining::C));
    // سلام: seen joins lam, lam joins alef, alef (right-joining) does
    // not join meem.
    assert_eq!(forms(&w("سلام")), [Form::Init, Form::Medi, Form::Fina, Form::Isol]);
    // A mark between is transparent; a space or ZWNJ breaks joining.
    assert_eq!(forms(&w("سَل")), [Form::Init, Form::None, Form::Fina]);
    assert_eq!(forms(&w("س ل")), [Form::Isol, Form::None, Form::Isol]);
    assert_eq!(forms(&w("س\u{200c}ل")), [Form::Isol, Form::None, Form::Isol]);
    // ZWJ and tatweel join.
    assert_eq!(forms(&w("س\u{200d}")), [Form::Init, Form::None]);
    assert_eq!(forms(&w("ـل")), [Form::None, Form::Fina]);
    // Hamza joins nothing.
    assert_eq!(forms(&w("بءب")), [Form::Isol, Form::None, Form::Isol]);
}

#[test]
fn plans_take_the_scripts_defaults_and_the_ranges() {
    let (features, masks) = plan(script::LATIN, &w("office"), &[]);
    let liga = features.iter().position(|f| f.0 == *b"liga").unwrap();
    assert!(masks.iter().all(|m| m & 1 << liga != 0));
    assert!(features.iter().any(|f| f.0 == *b"kern"));
    // A range turning liga off for its first three characters, and one
    // turning salt on with its second alternate for the rest.
    let ranges = [(3, vec![(*b"liga", 0)]), (3, vec![(*b"salt", 2)])];
    let (features, masks) = plan(script::LATIN, &w("office"), &ranges);
    let salt = features.iter().position(|f| f.0 == *b"salt").unwrap();
    assert_eq!(features[salt].1, 2);
    // Latin's ranges stand in place of its defaults (Windows, #829:
    // `ranges_replace_defaults`): liga is on nowhere, kern not planned.
    let liga = features.iter().position(|f| f.0 == *b"liga").unwrap();
    assert!(masks.iter().all(|m| m & 1 << liga == 0));
    assert!(!features.iter().any(|f| f.0 == *b"kern"));
    assert_eq!(masks.iter().map(|m| m & 1 << salt != 0).collect::<Vec<_>>(), [false, false, false, true, true, true]);
    // liga on for the first three, nothing for the rest.
    let (features, masks) = plan(script::LATIN, &w("office"), &[(3, vec![(*b"liga", 1)]), (3, vec![])]);
    let liga = features.iter().position(|f| f.0 == *b"liga").unwrap();
    assert_eq!(masks.iter().map(|m| m & 1 << liga != 0).collect::<Vec<_>>(), [true, true, true, false, false, false]);
    // Arabic keeps its defaults under a range.
    let (features, _) = plan(script::ARABIC, &w("سلام"), &[(4, vec![])]);
    assert!(features.iter().any(|f| f.0 == *b"rlig") && features.iter().any(|f| f.0 == *b"init"));
    assert!(ranges_replace_defaults(script::LATIN, 1) && !ranges_replace_defaults(script::LATIN, 0) && !ranges_replace_defaults(script::ARABIC, 1));
    // Arabic: each letter its form's feature alone.
    let (features, masks) = plan(script::ARABIC, &w("سلام"), &[]);
    let bit = |tag: &[u8; 4]| 1u64 << features.iter().position(|f| f.0 == *tag).unwrap();
    assert_eq!(masks.iter().map(|m| (m & bit(b"init") != 0, m & bit(b"medi") != 0, m & bit(b"fina") != 0, m & bit(b"isol") != 0)).collect::<Vec<_>>(), [
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true)
    ]);
    assert_eq!(script_tag(script::ARABIC), *b"arab");
    assert_eq!(script_tag(script::DEVANAGARI), *b"deva");
    assert_eq!(script_tag(script::CONTROL), [0; 4]);
}

#[test]
fn substitution_rebuilds_clusters_and_visual_attributes() {
    // "fia": f i -> fi; the run's clusters are 0 0 1 (two units, one
    // glyph), the ligature a cluster start of a character.
    let t = table(&[(b"liga", &[0])], &[(4, 0, vec![ligature(&[10], &[(&[11], 100)])])]);
    let text = w("fia");
    let run = shape_logical(&text, Analysis::new(script::LATIN, false, 0), 0, |_, code| ttfont::LinkedGlyph { font: 0, glyph: code as u16 - 92, visible: true });
    let ids: Vec<u16> = run.glyphs.iter().map(|g| g.glyph).collect();
    assert_eq!(ids, [10, 13, 5]);
    let ids = vec![10, 11, 5];
    let (out, glyphs) = substitute(Tables { gsub: Some(&t), ..Default::default() }, *b"latn", [0; 4], script::LATIN, &text, &[], &run, &ids, 0);
    assert_eq!(out.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [100, 5]);
    assert_eq!(out.cluster_of, [0, 0, 1]);
    assert_eq!(out.attrs, [CLUSTER_START | JUSTIFY_CHARACTER, CLUSTER_START | JUSTIFY_CHARACTER]);
    assert_eq!(glyphs.len(), 2);
    // Right to left the cluster names its rightmost glyph.
    let shaped = finish(out, Analysis::new(script::ARABIC, true, 1));
    assert_eq!(shaped.clusters, [1, 1, 0]);
}

/// #949: a Hebrew point with no letter is shaped on a dotted circle only
/// in a font whose GSUB and GPOS both list `hebr` (Windows Server 2025,
/// run 50509428693, uspprobe's `r1002` lines: DejaVu Sans and Liberation
/// Sans without GSUB, without GPOS or without the `hebr` script of
/// either shape a sheva alone as one glyph); and the font's own GSUB may
/// take the circle out again, as Tahoma's, Arial's and Segoe UI's do
/// (run 50510770440: DejaVu Sans with a `ccmp` ligature of the circle
/// and a point into the point alone shapes a sheva as one glyph; Tahoma
/// with its ligatures that start with the circle taken out, as two).
#[test]
fn a_hebrew_point_is_put_on_a_circle_the_fonts_gsub_may_take_out() {
    let (hebr, latn) = (table_of(b"hebr", &[], &[]), table_of(b"latn", &[], &[]));
    assert!(shapes_circles(script::HEBREW, Some(&hebr), Some(&hebr)));
    assert!(!shapes_circles(script::HEBREW, Some(&hebr), None));
    assert!(!shapes_circles(script::HEBREW, None, Some(&hebr)));
    assert!(!shapes_circles(script::HEBREW, Some(&hebr), Some(&latn)));
    assert!(!shapes_circles(script::HEBREW, Some(&latn), Some(&hebr)));
    // (Arabic and Thai as before: not measured.)
    assert!(shapes_circles(script::ARABIC, None, None) && shapes_circles(script::THAI, None, None));
    // A sheva alone: the circle, then the sheva, in logical order; the
    // font's `ccmp` ligature of the two is the sheva's glyph alone.
    let text = [0x05B0];
    let analysis = Analysis::new(script::HEBREW, true, 1);
    let run = shape_logical_how(&text, analysis, 3, None, true, |_, code| ttfont::LinkedGlyph { font: 0, glyph: code as u16, visible: true });
    let ids: Vec<u16> = run.glyphs.iter().map(|g| g.glyph).collect();
    assert_eq!(ids, [0x25CC, 0x05B0]);
    let t = table_of(b"hebr", &[(b"ccmp", &[0])], &[(4, 0, vec![ligature(&[0x25CC], &[(&[0x05B0], 0x05B0)])])]);
    let (out, _) = substitute(Tables { gsub: Some(&t), ..Default::default() }, *b"hebr", [0; 4], script::HEBREW, &text, &[], &run, &ids, 0);
    assert_eq!(out.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0x05B0]);
    assert_eq!(out.cluster_of, [0]);
    // Without the ligature the circle stays.
    let t = table_of(b"hebr", &[(b"ccmp", &[])], &[]);
    let (out, _) = substitute(Tables { gsub: Some(&t), ..Default::default() }, *b"hebr", [0; 4], script::HEBREW, &text, &[], &run, &ids, 0);
    assert_eq!(out.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0x25CC, 0x05B0]);
}

// ── OTW's fonts through the calls ────────────────────────────────────────

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "GDI32.dll", name, args) as u32
}

fn usp(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "USP10.dll", name, args) as u32
}

/// A memory DC with `face` at -`size` pixels, or None when the fonts
/// folder lacks it.
fn dc_with(ctx: &ApiContext, memory: &mut Sparse, face: &str, size: i32) -> Option<u32> {
    crate::win32::fonts::db().family_index(face)?;
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, 320, 40]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-size).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    Some(hdc)
}

fn put(memory: &mut Sparse, at: u32, text: &str) -> u32 {
    let units = w(text);
    let _ = memory.write_bytes(at, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    units.len() as u32
}

fn read16(memory: &mut Sparse, at: u32, n: u32) -> Vec<u16> {
    (0..n).map(|i| get16(memory, at + 2 * i)).collect()
}

fn get16(memory: &mut Sparse, at: u32) -> u16 {
    let b = memory.read_bytes(at, 2).unwrap();
    u16::from_le_bytes([b[0], b[1]])
}

fn set16(memory: &mut Sparse, at: u32, value: u16) {
    let _ = memory.write_bytes(at, &value.to_le_bytes());
}

fn read32(memory: &mut Sparse, at: u32, n: u32) -> Vec<i32> {
    (0..n).map(|i| memory.read_u32(at + 4 * i).unwrap() as i32).collect()
}

/// ScriptShape of the text at 0x1000 with the analysis at 0x2004: the
/// result, glyphs, clusters and visual attributes.
fn shape_call(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, analysis: Analysis) -> (u32, Vec<u16>, Vec<u16>, Vec<u16>) {
    let _ = memory.write_u32(0x2200, 0);
    let _ = memory.write_u32(0x2004, analysis.0);
    let hr = usp(ctx, memory, "ScriptShape", &[hdc, 0x2200, 0x1000, len, 64, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]);
    let n = memory.read_u32(0x2600).unwrap_or(0);
    (hr, read16(memory, 0x2300, n), read16(memory, 0x2400, len), read16(memory, 0x2500, n))
}

/// ScriptPlace of what shape_call left: advances and offsets.
fn place_call(ctx: &ApiContext, memory: &mut Sparse, n: u32) -> (Vec<i32>, Vec<i32>) {
    assert_eq!(usp(ctx, memory, "ScriptPlace", &[0, 0x2200, 0x2300, n, 0x2500, 0x2004, 0x2700, 0x2800, 0x2900]), S_OK);
    (read32(memory, 0x2700, n), read32(memory, 0x2800, n * 2))
}

#[test]
fn salam_takes_its_joining_forms_and_lam_alef_in_tahoma_and_dejavu() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let arabic = Analysis::new(script::ARABIC, true, 1);
    // seen.init, lam-alef.fina, meem (isolated), from the right.
    for (face, want) in [("Tahoma", [449, 848, 775]), ("DejaVu Sans", [1390, 5366, 5293])] {
        let Some(hdc) = dc_with(&ctx, &mut memory, face, 20) else { continue };
        let len = put(&mut memory, 0x1000, "سلام");
        let (hr, glyphs, clusters, visattrs) = shape_call(&ctx, &mut memory, hdc, len, arabic);
        assert_eq!(hr, S_OK, "{face}");
        assert_eq!(glyphs, want, "{face}");
        // Lam and alef share the ligature (visual glyph 1).
        assert_eq!(clusters, [2, 1, 1, 0], "{face}");
        assert!(visattrs.iter().all(|v| v & CLUSTER_START != 0), "{face}");
        let (advances, _) = place_call(&ctx, &mut memory, 3);
        assert!(advances.iter().all(|&a| a > 0), "{face}: {advances:?}");
    }
}

#[test]
fn arabic_in_a_font_without_it_is_not_in_the_font_but_a_string_falls_back() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(hdc) = dc_with(&ctx, &mut memory, "Segoe UI", 20) else { return };
    let len = put(&mut memory, 0x1000, "سلام");
    let (hr, ..) = shape_call(&ctx, &mut memory, hdc, len, Analysis::new(script::ARABIC, true, 1));
    assert_eq!(hr, USP_E_SCRIPT_NOT_IN_FONT);
    // Latin in the same font is fine.
    let len = put(&mut memory, 0x1000, "abc");
    assert_eq!(shape_call(&ctx, &mut memory, hdc, len, Analysis::new(script::LATIN, false, 0)).0, S_OK);
    // ScriptStringAnalyse with SSA_FALLBACK shapes it in DejaVu Sans
    // (linked to Segoe UI): three glyphs.
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let len = put(&mut memory, 0x1000, "سلام");
    let hr = usp(&ctx, &mut memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS | SSA_FALLBACK, 0, 0, 0, 0, 0, 0, 0x800]);
    assert_eq!(hr, S_OK);
    let ssa = memory.read_u32(0x800).unwrap();
    let glyphs = with_string(&ctx, u64::from(ssa), |s| s.runs[0].shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<u16>>()).unwrap();
    assert_eq!(glyphs, [1390, 5366, 5293]);
    // Its widths still add up, its last character's trailing edge the
    // width (lam and alef share the ligature's).
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
    let size = usp(&ctx, &mut memory, "ScriptString_pSize", &[ssa]);
    let width = memory.read_u32(size).unwrap() as i32;
    assert_eq!(read32(&mut memory, 0xA00, 4).iter().sum::<i32>(), width);
}

#[test]
fn carlito_makes_office_a_ligature_and_kerns_av() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(hdc) = dc_with(&ctx, &mut memory, "Carlito", 40) else { return };
    let latin = Analysis::new(script::LATIN, false, 0);
    let len = put(&mut memory, 0x1000, "office");
    let (hr, glyphs, clusters, _) = shape_call(&ctx, &mut memory, hdc, len, latin);
    assert_eq!(hr, S_OK);
    // o, ffi (U+FB03's glyph), c, e.
    assert_eq!(glyphs, [111, 76, 49, 59]);
    assert_eq!(clusters, [0, 1, 1, 1, 2, 3]);
    // ScriptShapeOpenType with liga off for the whole run: six glyphs.
    let records = 0x3000;
    let _ = memory.write_u32(records, u32::from_le_bytes(*b"liga"));
    let _ = memory.write_u32(records + 4, 0);
    let _ = memory.write_u32(0x3100, records);
    let _ = memory.write_u32(0x3104, 1);
    let _ = memory.write_u32(0x3200, 0x3100);
    let _ = memory.write_u32(0x3300, len);
    let hr = usp(&ctx, &mut memory, "ScriptShapeOpenType", &[hdc, 0x2200, 0x2004, LATN, 0, 0x3300, 0x3200, 1, 0x1000, len, 64, 0x2400, 0x3400, 0x2300, 0x3500, 0x2600]);
    assert_eq!(hr, S_OK);
    assert_eq!(memory.read_u32(0x2600), Some(6));
    // A range of no features: six too; of liga on: the ligature.
    let _ = memory.write_u32(0x3104, 0);
    let hr = usp(&ctx, &mut memory, "ScriptShapeOpenType", &[hdc, 0x2200, 0x2004, LATN, 0, 0x3300, 0x3200, 1, 0x1000, len, 64, 0x2400, 0x3400, 0x2300, 0x3500, 0x2600]);
    assert_eq!((hr, memory.read_u32(0x2600)), (S_OK, Some(6)));
    let _ = memory.write_u32(records + 4, 1);
    let _ = memory.write_u32(0x3104, 1);
    let hr = usp(&ctx, &mut memory, "ScriptShapeOpenType", &[hdc, 0x2200, 0x2004, LATN, 0, 0x3300, 0x3200, 1, 0x1000, len, 64, 0x2400, 0x3400, 0x2300, 0x3500, 0x2600]);
    assert_eq!((hr, memory.read_u32(0x2600)), (S_OK, Some(4)));
    let _ = memory.write_u32(records + 4, 0);
    // A script tag of 0 is refused: Windows' E_INVALIDARG whatever the
    // ranges (#829, run 50312675457, Calibri and Carlito).
    let hr = usp(&ctx, &mut memory, "ScriptShapeOpenType", &[hdc, 0x2200, 0x2004, 0, 0, 0x3300, 0x3200, 1, 0x1000, len, 64, 0x2400, 0x3400, 0x2300, 0x3500, 0x2600]);
    assert_eq!(hr, E_INVALIDARG);
    let hr = usp(&ctx, &mut memory, "ScriptShapeOpenType", &[hdc, 0x2200, 0x2004, 0, 0, 0, 0, 0, 0x1000, len, 64, 0x2400, 0x3400, 0x2300, 0x3500, 0x2600]);
    assert_eq!(hr, E_INVALIDARG);
    // Without ranges: the ligature, as ScriptShape (Windows: 111 76 49 59).
    let hr = usp(&ctx, &mut memory, "ScriptShapeOpenType", &[hdc, 0x2200, 0x2004, LATN, 0, 0, 0, 0, 0x1000, len, 64, 0x2400, 0x3400, 0x2300, 0x3500, 0x2600]);
    assert_eq!((hr, memory.read_u32(0x2600)), (S_OK, Some(4)));
    // Kerning: A V closer than their advances.
    let len = put(&mut memory, 0x1000, "AV");
    let (_, glyphs, _, _) = shape_call(&ctx, &mut memory, hdc, len, latin);
    let (advances, _) = place_call(&ctx, &mut memory, 2);
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    assert!(advances[0] < font.advance(glyphs[0]), "{advances:?}");
    assert_eq!(advances[1], font.advance(glyphs[1]));
    // ScriptPlaceOpenType with kern off: the plain advances.
    let _ = memory.write_u32(0x3000, u32::from_le_bytes(*b"kern"));
    let _ = memory.write_u32(0x3300, len);
    let (v0, v1) = (get16(&mut memory, 0x2500), get16(&mut memory, 0x2502));
    set16(&mut memory, 0x3600, v0);
    set16(&mut memory, 0x3604, v1);
    let hr = usp(&ctx, &mut memory, "ScriptPlaceOpenType", &[hdc, 0x2200, 0x2004, LATN, 0, 0x3300, 0x3200, 1, 0x1000, 0x2400, 0x3400, len, 0x2300, 0x3600, 2, 0x2700, 0x2800, 0]);
    assert_eq!(hr, S_OK);
    assert_eq!(read32(&mut memory, 0x2700, 2), [font.advance(glyphs[0]), font.advance(glyphs[1])]);
    // A range of no features: not kerned either (Windows: 19 18, where
    // no ranges give 18 18; run 50315332375).
    let _ = memory.write_u32(0x3104, 0);
    let hr = usp(&ctx, &mut memory, "ScriptPlaceOpenType", &[hdc, 0x2200, 0x2004, LATN, 0, 0x3300, 0x3200, 1, 0x1000, 0x2400, 0x3400, len, 0x2300, 0x3600, 2, 0x2700, 0x2800, 0]);
    assert_eq!(hr, S_OK);
    assert_eq!(read32(&mut memory, 0x2700, 2), [font.advance(glyphs[0]), font.advance(glyphs[1])]);
    // kern on in the range, or no ranges: kerned.
    let _ = memory.write_u32(0x3004, 1);
    let _ = memory.write_u32(0x3104, 1);
    for ranges in [1, 0] {
        let hr = usp(&ctx, &mut memory, "ScriptPlaceOpenType", &[hdc, 0x2200, 0x2004, LATN, 0, 0x3300, 0x3200, ranges, 0x1000, 0x2400, 0x3400, len, 0x2300, 0x3600, 2, 0x2700, 0x2800, 0]);
        assert_eq!(hr, S_OK);
        assert!(read32(&mut memory, 0x2700, 2)[0] < font.advance(glyphs[0]), "ranges {ranges}");
    }
    let _ = memory.write_u32(0x3004, 0);
    let refused = usp(&ctx, &mut memory, "ScriptPlaceOpenType", &[hdc, 0x2200, 0x2004, 0, 0, 0x3300, 0x3200, 1, 0x1000, 0x2400, 0x3400, len, 0x2300, 0x3600, 2, 0x2700, 0x2800, 0]);
    assert_eq!(refused, E_INVALIDARG);
}

/// A letter with one combining mark is the font's precomposed glyph,
/// both characters its cluster, as Windows' ScriptShape has it (#829,
/// run 50312675457, DejaVu Sans: "a" + U+0301 is glyph 163, "A" + U+0301
/// 131; "x" + U+0301, with no precomposed character, 91 690; "e" with
/// two acutes 72 690 690).
#[test]
fn a_letter_and_its_one_mark_are_the_precomposed_glyph() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(hdc) = dc_with(&ctx, &mut memory, "DejaVu Sans", 32) else { return };
    let latin = Analysis::new(script::LATIN, false, 0);
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    for (text, want, want_clusters) in [("a\u{301}", vec![163], vec![0, 0]), ("A\u{301}", vec![131], vec![0, 0]), ("x\u{301}", vec![91, 690], vec![0, 0]), ("e\u{301}\u{301}", vec![72, 690, 690], vec![0, 0, 0]), ("a\u{301} b", vec![163, 3, 69], vec![0, 0, 1, 2])] {
        let len = put(&mut memory, 0x1000, text);
        let (hr, glyphs, clusters, _) = shape_call(&ctx, &mut memory, hdc, len, latin);
        assert_eq!((hr, glyphs, clusters), (S_OK, want, want_clusters), "{text}");
    }
    assert_eq!(font.glyph(0xE1), 163);
}

#[test]
fn dejavus_acute_sits_on_its_base_by_gpos() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(hdc) = dc_with(&ctx, &mut memory, "DejaVu Sans", 32) else { return };
    let latin = Analysis::new(script::LATIN, false, 0);
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    let s = font.ppem / font.upem();
    let _ = s;
    // "x" has no precomposed form with the acute, so the mark stays a
    // glyph (Windows: 91 690) and GPOS puts it over the letter.
    let len = put(&mut memory, 0x1000, "x\u{301}");
    let (hr, glyphs, clusters, visattrs) = shape_call(&ctx, &mut memory, hdc, len, latin);
    assert_eq!(hr, S_OK);
    assert_eq!(glyphs, [91, 690]);
    assert_eq!(clusters, [0, 0]);
    assert_eq!(visattrs[1] & DIACRITIC, DIACRITIC);
    let (advances, offsets) = place_call(&ctx, &mut memory, 2);
    assert_eq!(advances[1], 0);
    // Back over the letter: within its advance.
    assert!(offsets[2] < 0 && offsets[2] > -advances[0], "{offsets:?}");
}

#[test]
fn the_font_tag_calls_name_tahomas_arabic() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(hdc) = dc_with(&ctx, &mut memory, "Tahoma", 20) else { return };
    let tag = |t: &[u8; 4]| u32::from_le_bytes(*t);
    let tags = |memory: &mut Sparse, n: u32| read32(memory, 0x4000, n).iter().map(|&t| (t as u32).to_le_bytes()).collect::<Vec<[u8; 4]>>();
    let _ = memory.write_u32(0x2200, 0);
    // All scripts, then the analysis' one.
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontScriptTags", &[hdc, 0x2200, 0, 16, 0x4000, 0x4100]), S_OK);
    let n = memory.read_u32(0x4100).unwrap();
    assert!(tags(&mut memory, n).contains(b"arab"));
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontScriptTags", &[hdc, 0x2200, 0, 1, 0x4000, 0x4100]), E_OUTOFMEMORY);
    let _ = memory.write_u32(0x2004, Analysis::new(script::ARABIC, true, 1).0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontScriptTags", &[hdc, 0x2200, 0x2004, 16, 0x4000, 0x4100]), S_OK);
    assert_eq!((memory.read_u32(0x4100), tags(&mut memory, 1)), (Some(1), vec![*b"arab"]));
    let _ = memory.write_u32(0x2008, Analysis::new(script::DEVANAGARI, false, 0).0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontScriptTags", &[hdc, 0x2200, 0x2008, 16, 0x4000, 0x4100]), USP_E_SCRIPT_NOT_IN_FONT);
    // Its features: the joining forms, rlig, mark, mkmk.
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontFeatureTags", &[hdc, 0x2200, 0, tag(b"arab"), 0, 32, 0x4000, 0x4100]), S_OK);
    let n = memory.read_u32(0x4100).unwrap();
    let features = tags(&mut memory, n);
    for f in [b"init", b"medi", b"fina", b"rlig", b"mark", b"mkmk"] {
        assert!(features.contains(f), "{features:?}");
    }
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontLanguageTags", &[hdc, 0x2200, 0, tag(b"arab"), 8, 0x4000, 0x4100]), S_OK);
    // seen (436) by init: its initial form (775); its alternates: itself,
    // then that.
    assert_eq!(usp(&ctx, &mut memory, "ScriptSubstituteSingleGlyph", &[hdc, 0x2200, 0, tag(b"arab"), 0, tag(b"init"), 1, 436, 0x4200]), S_OK);
    assert_eq!(get16(&mut memory, 0x4200), 775);
    assert_eq!(usp(&ctx, &mut memory, "ScriptSubstituteSingleGlyph", &[hdc, 0x2200, 0, tag(b"arab"), 0, tag(b"init"), 0, 436, 0x4200]), S_OK);
    assert_eq!(get16(&mut memory, 0x4200), 436);
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontAlternateGlyphs", &[hdc, 0x2200, 0, tag(b"arab"), 0, tag(b"init"), 436, 8, 0x4200, 0x4100]), S_OK);
    assert_eq!((memory.read_u32(0x4100), read16(&mut memory, 0x4200, 2)), (Some(2), vec![436, 775]));
    // ScriptPositionSingleGlyph: no single adjustment of kern: as given.
    let args = [hdc, 0x2200, 0, tag(b"arab"), 0, tag(b"kern"), 1, 436, 12, 3, 4, 0x4300, 0x4304];
    assert_eq!(usp(&ctx, &mut memory, "ScriptPositionSingleGlyph", &args), S_OK);
    assert_eq!(read32(&mut memory, 0x4300, 3), [12, 3, 4]);
    // Bad arguments.
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontScriptTags", &[hdc, 0x2200, 0, 0, 0x4000, 0x4100]), E_INVALIDARG);
}

#[test]
fn the_opentype_calls_have_their_32_and_64_bit_entries() {
    use crate::win32::dlls::Dll;
    for (name, count) in [
        ("ScriptShapeOpenType", 16),
        ("ScriptPlaceOpenType", 18),
        ("ScriptGetFontScriptTags", 6),
        ("ScriptGetFontLanguageTags", 7),
        ("ScriptGetFontFeatureTags", 8),
        ("ScriptGetFontAlternateGlyphs", 10),
        ("ScriptSubstituteSingleGlyph", 9),
        ("ScriptPositionSingleGlyph", 13),
    ] {
        assert_eq!(DLL.arg_count32("usp10.dll", name).flatten(), Some(count), "{name}");
    }
    // A 64-bit caller's GOFFSET is one argument.
    assert_eq!(DLL.arg_count64("usp10.dll", &ImportName::ByName("ScriptPositionSingleGlyph".into())).flatten(), Some(12));
}

#[test]
fn a_64_bit_callers_goffset_is_split() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let Some(hdc) = dc_with(&ctx, &mut memory, "Tahoma", 20) else { return };
    let _ = memory.write_u64(0x2200, 0);
    let goffset = 3u64 | (4u64 << 32);
    let args = [u64::from(hdc), 0x2200, 0, u64::from(u32::from_le_bytes(*b"arab")), 0, u64::from(u32::from_le_bytes(*b"kern")), 1, 436, 12, goffset, 0x4300, 0x4304];
    assert_eq!(call(&ctx, &mut memory, "ScriptPositionSingleGlyph", &args).unwrap().wide, Some(0));
    assert_eq!(read32(&mut memory, 0x4300, 3), [12, 3, 4]);
}

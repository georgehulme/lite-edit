//! Behaviour tests for selections, operations, history and the clipboard.

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use edit::{
        BlockBox, Brush, BrushShape, Clipboard, EditError, History, MagicOptions, MagicScope,
        MatchMode, Matcher, Mirror, PasteOptions, Rotation, Selection, brush, create_region,
        delete_region, fill, magic_select, mirror_selection, move_selection, rename_region,
        replace, resize_region, rotate_selection,
    };
    use schematic::nbt::{Compound, List, Tag};
    use schematic::{BlockState, Region, Schematic};

    fn state(text: &str) -> BlockState {
        BlockState::parse(text).unwrap()
    }

    fn doc(size: [i32; 3]) -> Schematic {
        let mut s = Schematic::new("test");
        s.add_region(Region::new("main", [0; 3], size).unwrap())
            .unwrap();
        s
    }

    fn region(s: &Schematic) -> &Region {
        &s.regions()[0]
    }

    fn region_mut(s: &mut Schematic) -> &mut Region {
        &mut s.regions_mut()[0]
    }

    fn chest_entity(items: i32) -> Compound {
        Compound::from([
            ("id".to_owned(), Tag::from("minecraft:chest")),
            ("Items".to_owned(), Tag::Int(items)),
        ])
    }

    fn bx(a: [i32; 3], b: [i32; 3]) -> BlockBox {
        BlockBox::new(a, b)
    }

    fn point(p: [i32; 3]) -> Selection {
        Selection::from_box(0, BlockBox::point(p))
    }

    #[test]
    fn selection_algebra_counts_overlaps_exactly() {
        let a = bx([0; 3], [3; 3]);
        let b = bx([2; 3], [5; 3]);
        let mut union = Selection::from_box(0, a);
        union.add_box(b);
        union.add_box(bx([1; 3], [2; 3]));
        assert_eq!(union.count(), 64 + 64 - 8);
        let positions: Vec<_> = union.positions().collect();
        assert_eq!(positions.len(), 120);
        assert_eq!(positions.iter().collect::<BTreeSet<_>>().len(), 120);
        assert_eq!(positions, union.positions().collect::<Vec<_>>());
        assert_eq!(union.bounds(), Some(bx([0; 3], [5; 3])));

        let mut inter = Selection::from_box(0, a);
        inter.intersect_with(&Selection::from_box(0, b));
        assert_eq!(inter.count(), 8);

        let mut diff = Selection::from_box(0, a);
        diff.subtract_box(b);
        assert_eq!(diff.count(), 56);
        assert!(!diff.contains([2, 2, 2]) && diff.contains([1, 2, 2]));

        assert_eq!(union.inverted([6, 6, 6]).count(), 216 - 120);

        // Voxels mixed with boxes, including across section borders.
        let mut voxels = Selection::new(0);
        for p in [[1, 1, 1], [20, 20, 20], [-1, 0, 0], [16, 3, 3]] {
            voxels.insert(p);
        }
        assert_eq!(voxels.bounds(), Some(bx([-1, 0, 0], [20, 20, 20])));
        let mut mixed = Selection::from_box(0, bx([0; 3], [17, 3, 3]));
        mixed.union_with(&voxels);
        assert_eq!(mixed.count(), 18 * 4 * 4 + 2);
        mixed.subtract_selection(&voxels);
        assert_eq!(mixed.count(), 18 * 4 * 4 - 2);
        assert!(!mixed.contains([16, 3, 3]) && mixed.contains([17, 3, 3]));
        assert_eq!(mixed.positions().count(), 18 * 4 * 4 - 2);
        let mut only = Selection::from_box(0, bx([0; 3], [17, 3, 3]));
        only.intersect_with(&voxels);
        assert_eq!(
            only.positions().collect::<Vec<_>>(),
            [[1, 1, 1], [16, 3, 3]]
        );
    }

    #[test]
    fn magic_select_connected_vs_global() {
        let mut s = doc([8, 2, 8]);
        let r = region_mut(&mut s);
        for x in 0..4 {
            r.set_block([x, 0, 0], &state("minecraft:stone")).unwrap();
        }
        r.set_block([6, 0, 0], &state("minecraft:stone")).unwrap();
        r.set_block([0, 1, 0], &state("minecraft:oak_stairs[facing=north]"))
            .unwrap();
        r.set_block([1, 1, 0], &state("minecraft:oak_stairs[facing=east]"))
            .unwrap();
        let r = region(&s);
        let connected = magic_select(r, 0, [0, 0, 0], MagicOptions::default()).unwrap();
        assert_eq!(connected.count(), 4);
        assert!(!connected.contains([6, 0, 0]));
        let global = MagicOptions {
            scope: MagicScope::Global,
            ..MagicOptions::default()
        };
        assert_eq!(magic_select(r, 0, [0, 0, 0], global).unwrap().count(), 5);
        let exact = magic_select(r, 0, [0, 1, 0], MagicOptions::default()).unwrap();
        assert_eq!(exact.count(), 1);
        let by_name = MagicOptions {
            mode: MatchMode::BlockName,
            ..MagicOptions::default()
        };
        assert_eq!(magic_select(r, 0, [0, 1, 0], by_name).unwrap().count(), 2);
        let air = magic_select(r, 0, [7, 1, 7], global).unwrap();
        assert_eq!(air.count(), 8 * 2 * 8 - 7);
        assert!(magic_select(r, 0, [8, 0, 0], global).is_none());
    }

    #[test]
    fn fill_then_undo_restores_states_and_block_entities() {
        let mut s = doc([4, 4, 4]);
        let r = region_mut(&mut s);
        r.set_block(
            [1, 0, 1],
            &state("minecraft:chest[facing=west,type=single]"),
        )
        .unwrap();
        r.set_block_entity([1, 0, 1], chest_entity(3)).unwrap();
        r.set_block([2, 2, 2], &state("minecraft:oak_log[axis=x]"))
            .unwrap();
        let original = s.clone();

        let mut history = History::default();
        let sel = Selection::from_box(0, bx([0; 3], [5, 3, 3]));
        let planned = fill(&s, &sel, &state("minecraft:stone")).unwrap();
        assert_eq!(planned.clipped, 2 * 4 * 4);
        history.apply(&mut s, planned.edit).unwrap();
        assert!(region(&s).block_entity([1, 0, 1]).is_none());
        assert_eq!(region(&s).non_air_count(), 64);

        history.undo(&mut s).unwrap().unwrap();
        assert_eq!(s, original);
        assert_eq!(
            region(&s).block_entity([1, 0, 1]).unwrap()["Items"],
            Tag::Int(3)
        );
        history.redo(&mut s).unwrap().unwrap();
        assert_eq!(region(&s).non_air_count(), 64);
        history.undo(&mut s).unwrap().unwrap();
        assert_eq!(s, original);
    }

    #[test]
    fn replace_by_name_keeps_compatible_properties() {
        let mut s = doc([4, 1, 1]);
        let r = region_mut(&mut s);
        r.set_block(
            [0, 0, 0],
            &state("minecraft:oak_stairs[facing=east,half=top,shape=straight,waterlogged=false]"),
        )
        .unwrap();
        r.set_block([1, 0, 0], &state("minecraft:stone")).unwrap();
        let sel = Selection::from_box(0, bx([0; 3], [3, 0, 0]));
        let to = state("minecraft:spruce_stairs[facing=north,half=bottom,shape=straight]");
        let by_name = Matcher::Name("minecraft:oak_stairs".to_owned());
        let planned = replace(&s, &sel, &by_name, &to).unwrap();
        assert_eq!(planned.edit.block_change_count(), 1);
        planned.edit.apply(&mut s).unwrap();
        assert_eq!(
            region(&s).block([0, 0, 0]),
            Some(&state(
                "minecraft:spruce_stairs[facing=east,half=top,shape=straight]"
            ))
        );
        let exact = Matcher::AnyOf(vec![Matcher::Exact(state("minecraft:stone"))]);
        replace(&s, &sel, &exact, &to)
            .unwrap()
            .edit
            .apply(&mut s)
            .unwrap();
        assert_eq!(region(&s).block([1, 0, 0]), Some(&to));
    }

    fn entity(pos: [f64; 3], yaw: f32) -> Compound {
        Compound::from([
            ("id".to_owned(), Tag::from("minecraft:armor_stand")),
            ("Pos".to_owned(), Tag::List(List::of_doubles(pos))),
            (
                "Rotation".to_owned(),
                Tag::List(List::from_tags(vec![Tag::Float(yaw), Tag::Float(0.0)]).unwrap()),
            ),
        ])
    }

    fn stairs_and_chest() -> Schematic {
        let mut s = doc([9, 3, 9]);
        let r = region_mut(&mut s);
        r.set_block(
            [3, 0, 2],
            &state("minecraft:oak_stairs[facing=north,half=bottom,shape=outer_left]"),
        )
        .unwrap();
        r.set_block([5, 1, 4], &state("minecraft:chest[facing=east,type=left]"))
            .unwrap();
        r.set_block_entity([5, 1, 4], chest_entity(7)).unwrap();
        r.entities.push(entity([3.5, 1.0, 5.25], 30.0));
        s
    }

    #[test]
    fn rotating_four_times_is_identity() {
        let mut s = stairs_and_chest();
        let original = s.clone();
        let mut history = History::default();
        let mut sel = Selection::from_box(0, bx([2, 0, 2], [6, 2, 6]));
        for turn in 0..4 {
            let planned = rotate_selection(&s, &sel, [4, 1, 4], Rotation::Cw90).unwrap();
            assert_eq!((planned.clipped, planned.clipped_entities), (0, 0));
            sel = planned.selection.unwrap();
            history.apply(&mut s, planned.edit).unwrap();
            if turn == 0 {
                let r = region(&s);
                assert_eq!(
                    r.block([6, 0, 3]),
                    Some(&state(
                        "minecraft:oak_stairs[facing=east,half=bottom,shape=outer_left]"
                    ))
                );
                assert_eq!(
                    r.block([4, 1, 5]),
                    Some(&state("minecraft:chest[facing=south,type=left]"))
                );
                assert_eq!(r.block_entity([4, 1, 5]).unwrap()["x"], Tag::Int(4));
                assert!(r.block_entity([5, 1, 4]).is_none());
                assert_eq!(
                    r.entities[0]["Pos"],
                    Tag::List(List::of_doubles([3.75, 1.0, 3.5]))
                );
            }
        }
        assert_eq!(s, original);
        for _ in 0..4 {
            history.undo(&mut s).unwrap();
        }
        assert_eq!(s, original);
    }

    #[test]
    fn mirroring_twice_is_identity() {
        let mut s = stairs_and_chest();
        let original = s.clone();
        let sel = Selection::from_box(0, bx([2, 0, 2], [6, 2, 5]));
        for m in [Mirror::FrontBack, Mirror::LeftRight] {
            let once = mirror_selection(&s, &sel, m).unwrap();
            once.edit.apply(&mut s).unwrap();
            assert_ne!(s, original);
            if m == Mirror::FrontBack {
                let r = region(&s);
                assert_eq!(
                    r.block([5, 0, 2]),
                    Some(&state(
                        "minecraft:oak_stairs[facing=north,half=bottom,shape=outer_right]"
                    ))
                );
                assert_eq!(
                    r.block([3, 1, 4]),
                    Some(&state("minecraft:chest[facing=west,type=right]"))
                );
            }
            let twice = mirror_selection(&s, &once.selection.unwrap(), m).unwrap();
            twice.edit.apply(&mut s).unwrap();
            assert_eq!(s, original);
        }
    }

    #[test]
    fn move_with_overlapping_source_and_destination() {
        let mut s = doc([8, 1, 1]);
        let colours = ["red", "green", "blue", "white", "black"];
        for (x, c) in (0..).zip(colours) {
            region_mut(&mut s)
                .set_block([x, 0, 0], &state(&format!("minecraft:{c}_wool")))
                .unwrap();
        }
        let original = s.clone();
        let sel = Selection::from_box(0, bx([0; 3], [4, 0, 0]));
        let planned = move_selection(&s, &sel, [2, 0, 0]).unwrap();
        let moved = planned.selection.unwrap();
        assert_eq!(moved.bounds(), Some(bx([2, 0, 0], [6, 0, 0])));
        let mut history = History::default();
        history.apply(&mut s, planned.edit).unwrap();
        let r = region(&s);
        assert!(r.block([0, 0, 0]).unwrap().is_air());
        assert!(r.block([1, 0, 0]).unwrap().is_air());
        for (x, c) in (2..).zip(colours) {
            assert_eq!(
                r.block([x, 0, 0]).unwrap().name(),
                format!("minecraft:{c}_wool")
            );
        }
        let past_edge = move_selection(&s, &moved, [3, 0, 0]).unwrap();
        assert_eq!(past_edge.clipped, 2);
        history.undo(&mut s).unwrap();
        assert_eq!(s, original);
    }

    #[test]
    fn brush_stroke_is_one_undo_step() {
        let mut s = doc([16, 16, 16]);
        let original = s.clone();
        let mut history = History::default();
        let dab = Brush {
            shape: BrushShape::Sphere,
            radius: 2,
            state: state("minecraft:stone"),
            only_replace_air: true,
        };
        history.begin_group();
        for x in [2, 4, 6, 8] {
            let planned = brush(&s, 0, [x, 2, 2], &dab).unwrap();
            history.apply(&mut s, planned.edit).unwrap();
        }
        history.end_group();
        assert_eq!(history.undo_len(), 1);
        assert!(region(&s).non_air_count() > 33);
        let cube = Brush {
            shape: BrushShape::Cube,
            radius: 1,
            ..dab
        };
        assert_eq!(brush(&s, 0, [0, 0, 0], &cube).unwrap().clipped, 27 - 8);
        history.undo(&mut s).unwrap();
        assert_eq!(s, original);
        assert!(!history.can_undo());
    }

    #[test]
    fn history_budget_drops_oldest_steps() {
        let mut s = doc([16, 1, 1]);
        let one = |s: &Schematic, x: i32| {
            fill(s, &point([x, 0, 0]), &state("minecraft:stone"))
                .unwrap()
                .edit
        };
        let size = one(&s, 0).estimated_bytes();
        let budget = size * 2 + size / 2;
        let mut history = History::new(budget);
        for x in 0..5 {
            let e = one(&s, x);
            history.apply(&mut s, e).unwrap();
        }
        assert_eq!(history.undo_len(), 2);
        assert!(history.bytes() <= budget);
        assert!(history.undo(&mut s).unwrap().is_some());
        assert!(history.undo(&mut s).unwrap().is_some());
        assert!(history.undo(&mut s).unwrap().is_none());
        assert_eq!(region(&s).non_air_count(), 3);
        // The saved (initial) state was dropped, so this state is not it.
        assert!(history.is_dirty());
    }

    #[test]
    fn touched_sections_include_border_neighbours() {
        let mut s = doc([32, 40, 40]);
        let place = |s: &mut Schematic, p: [i32; 3]| {
            fill(s, &point(p), &state("minecraft:stone"))
                .unwrap()
                .edit
                .apply(s)
                .unwrap()
        };
        let t = place(&mut s, [5, 5, 5]);
        assert_eq!(t.sections[&0], BTreeSet::from([[0, 0, 0]]));
        let t = place(&mut s, [15, 0, 0]);
        assert_eq!(t.sections[&0], BTreeSet::from([[0, 0, 0], [1, 0, 0]]));
        let t = place(&mut s, [16, 16, 16]);
        let cube: BTreeSet<[i32; 3]> = (0..2)
            .flat_map(|x| (0..2).flat_map(move |y| (0..2).map(move |z| [x, y, z])))
            .collect();
        assert_eq!(t.sections[&0], cube);
        // No neighbour beyond the region's last section.
        let t = place(&mut s, [31, 20, 20]);
        assert_eq!(t.sections[&0], BTreeSet::from([[1, 1, 1]]));
    }

    #[test]
    fn dirty_flag_follows_saved_point() {
        let mut s = doc([4, 1, 1]);
        let mut history = History::default();
        assert!(!history.is_dirty());
        let sel = point([0; 3]);
        let e = fill(&s, &sel, &state("minecraft:stone")).unwrap().edit;
        history.apply(&mut s, e).unwrap();
        assert!(history.is_dirty());
        history.mark_saved();
        assert!(!history.is_dirty());
        history.undo(&mut s).unwrap();
        assert!(history.is_dirty());
        history.redo(&mut s).unwrap();
        assert!(!history.is_dirty());
        let e = fill(&s, &sel, &state("minecraft:dirt")).unwrap().edit;
        history.apply(&mut s, e).unwrap();
        assert!(history.is_dirty());
        history.undo(&mut s).unwrap();
        assert!(!history.is_dirty());
    }

    #[test]
    fn clipboard_paste_rotates_about_anchor() {
        let mut s = doc([8, 1, 8]);
        let r = region_mut(&mut s);
        r.set_block([0, 0, 0], &state("minecraft:oak_stairs[facing=north]"))
            .unwrap();
        r.set_block([1, 0, 0], &state("minecraft:chest[facing=north]"))
            .unwrap();
        r.set_block_entity([1, 0, 0], chest_entity(1)).unwrap();
        r.entities.push(entity([1.5, 0.0, 0.5], 0.0));
        let sel = Selection::from_box(0, bx([0; 3], [1, 0, 0]));
        let clip = Clipboard::copy(&s, &sel, [0, 0, 0]).unwrap();
        let options = PasteOptions {
            rotation: Some(Rotation::Cw90),
            skip_air: true,
            ..PasteOptions::default()
        };
        let planned = clip.paste(&s, 0, [5, 0, 5], options).unwrap();
        assert_eq!(planned.clipped, 0);
        planned.edit.apply(&mut s).unwrap();
        let r = region(&s);
        assert_eq!(
            r.block([5, 0, 5]),
            Some(&state("minecraft:oak_stairs[facing=east]"))
        );
        assert_eq!(
            r.block([5, 0, 6]),
            Some(&state("minecraft:chest[facing=east]"))
        );
        assert_eq!(r.block_entity([5, 0, 6]).unwrap()["Items"], Tag::Int(1));
        assert_eq!(r.entities.len(), 2);
        let edge = clip.paste(&s, 0, [7, 0, 7], options).unwrap();
        assert_eq!((edge.clipped, edge.clipped_entities), (1, 1));
    }

    #[test]
    fn region_operations_undo() {
        let mut s = doc([20, 2, 2]);
        region_mut(&mut s)
            .set_block([18, 0, 0], &state("minecraft:stone"))
            .unwrap();
        region_mut(&mut s)
            .set_block([2, 1, 1], &state("minecraft:dirt"))
            .unwrap();
        let original = s.clone();
        let mut history = History::default();

        let e = create_region(&s, "second", [0, 10, 0], [2, 2, 2]).unwrap();
        history.apply(&mut s, e).unwrap();
        assert!(matches!(
            rename_region(&s, 1, "main"),
            Err(EditError::DuplicateRegionName(_))
        ));
        let e = rename_region(&s, 1, "third").unwrap();
        history.apply(&mut s, e).unwrap();
        let e = delete_region(&s, 0).unwrap();
        assert!(history.apply(&mut s, e).unwrap().layout_changed);
        assert_eq!(s.regions()[0].name(), "third");
        history.undo(&mut s).unwrap();
        assert_eq!(s.regions()[0].name(), "main");

        let planned = resize_region(&s, 0, [1, 0, 0], [10, 2, 2]).unwrap();
        assert_eq!(planned.clipped, 1);
        history.apply(&mut s, planned.edit).unwrap();
        let r = region(&s);
        assert_eq!(r.position(), [1, 0, 0]);
        assert_eq!(r.block([1, 1, 1]).unwrap().name(), "minecraft:dirt");

        for _ in 0..3 {
            history.undo(&mut s).unwrap();
        }
        assert_eq!(s, original);
    }
}

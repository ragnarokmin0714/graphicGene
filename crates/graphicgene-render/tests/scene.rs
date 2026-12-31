use graphicgene_core::color::LinearRgba;
use graphicgene_core::doc::Document;
use graphicgene_core::geom::{Affine, Rect, Shape};
use graphicgene_core::node::{Brush, Node, NodeKind, Stroke};
use graphicgene_render::{CpuRenderer, RenderScene, Renderer};
use std::sync::Arc;
use tiny_skia::Pixmap;

fn doc_with_rect() -> (Document, graphicgene_core::NodeId) {
    let mut doc = Document::new();
    let node = Node::vector(
        "Rect",
        Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1),
        Some(LinearRgba::from_srgb8(255, 0, 0, 255)),
    );
    let id = doc.insert_detached(node);
    let root = doc.root();
    doc.attach(id, root, 0).unwrap();
    (doc, id)
}

#[test]
fn scene_bakes_world_transform_into_items() {
    let (mut doc, id) = doc_with_rect();
    doc.get_mut(id).unwrap().common.transform = Affine::translate((20.0, 30.0));

    let scene = RenderScene::build(&doc).unwrap();
    assert_eq!(scene.items.len(), 1);
    assert_eq!(scene.items[0].transform, Affine::translate((20.0, 30.0)));
    // Bounds are in document space; the antialiasing margin is added in
    // device space, where it is a pixel whatever the zoom.
    let b = scene.items[0].bounds;
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (20.0, 30.0, 30.0, 40.0));
}

#[test]
fn hidden_nodes_never_reach_the_scene() {
    let (mut doc, id) = doc_with_rect();
    doc.get_mut(id).unwrap().common.visible = false;
    assert!(RenderScene::build(&doc).unwrap().items.is_empty());
}

/// A translucent group is drawn as one picture, then faded — so its
/// shapes do not show through each other — and the shapes in it keep only
/// their own opacity.
#[test]
fn a_translucent_group_is_a_layer_of_its_own() {
    let mut doc = Document::new();
    let group = doc.insert_detached(Node::group("G"));
    let root = doc.root();
    doc.attach(group, root, 0).unwrap();
    doc.get_mut(group).unwrap().common.opacity = 0.5;

    let child = doc.insert_detached(Node::vector(
        "Rect",
        Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1),
        Some(LinearRgba::BLACK),
    ));
    doc.attach(child, group, 0).unwrap();
    doc.get_mut(child).unwrap().common.opacity = 0.5;

    let scene = RenderScene::build(&doc).unwrap();
    assert!((scene.items[0].opacity - 0.5).abs() < 1e-6);
    assert_eq!(scene.layers.len(), 1);
    assert_eq!(scene.layers[0].items, 0..1);
    assert!((scene.layers[0].opacity - 0.5).abs() < 1e-6);
}

#[test]
fn cpu_renderer_draws_the_fill() {
    let (doc, _) = doc_with_rect();
    let scene = RenderScene::build(&doc).unwrap();
    let mut pixmap = Pixmap::new(32, 32).unwrap();
    let mut renderer = CpuRenderer::new();

    renderer
        .render(
            &scene,
            Affine::IDENTITY,
            Rect::new(0.0, 0.0, 32.0, 32.0),
            &mut pixmap,
        )
        .unwrap();

    let px = pixmap.pixel(5, 5).unwrap();
    assert_eq!((px.red(), px.green(), px.blue()), (255, 0, 0));
    let outside = pixmap.pixel(25, 25).unwrap();
    assert_eq!(
        (outside.red(), outside.alpha()),
        (255, 255),
        "outside the rect is the artboard's white"
    );
}

#[test]
fn dirty_rect_culls_items_outside_it() {
    let (doc, _) = doc_with_rect();
    let scene = RenderScene::build(&doc).unwrap();
    let mut pixmap = Pixmap::new(32, 32).unwrap();
    let mut renderer = CpuRenderer::new();

    renderer
        .render(
            &scene,
            Affine::IDENTITY,
            Rect::new(20.0, 20.0, 32.0, 32.0),
            &mut pixmap,
        )
        .unwrap();

    assert_eq!(
        pixmap.pixel(5, 5).unwrap().alpha(),
        0,
        "culled, nothing drawn"
    );
}

#[test]
fn the_view_scales_and_moves_everything_including_the_artboard() {
    let (doc, _) = doc_with_rect();
    let mut scene = RenderScene::build(&doc).unwrap();
    scene.background = Some(LinearRgba::BLACK);
    let mut pixmap = Pixmap::new(64, 64).unwrap();
    // 2x zoom with the document origin at (10, 10).
    let view = Affine::translate((10.0, 10.0)) * Affine::scale(2.0);
    CpuRenderer::new()
        .render(&scene, view, Rect::new(0.0, 0.0, 64.0, 64.0), &mut pixmap)
        .unwrap();
    let px = |x, y| {
        let p = pixmap.pixel(x, y).unwrap();
        (p.red(), p.green(), p.blue())
    };
    assert_eq!(px(5, 5), (0, 0, 0), "the backdrop, outside the artboard");
    assert_eq!(px(25, 25), (255, 0, 0), "the rect, now 20 px wide from 10");
    assert_eq!(px(35, 35), (255, 255, 255), "the artboard beyond it");
}

#[test]
fn every_artboard_is_a_page_under_the_artwork() {
    use graphicgene_core::geom::Affine;
    let mut doc = Document::new();
    let mut board = Node::artboard("Artboard 2", 100.0, 50.0);
    board.common.transform = Affine::translate((1000.0, 0.0));
    let boards = doc.boards();
    let id = doc.insert_detached(board);
    doc.attach(id, boards, 1).unwrap();
    let scene = RenderScene::build(&doc).unwrap();
    let pages: Vec<_> = scene.artboards.iter().map(|a| a.rect).collect();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[1], Rect::new(1000.0, 0.0, 1100.0, 50.0));
    assert!(scene.items.is_empty(), "a page is not an item");
}

/// Fitting a brush stroke's outline is too dear for every frame of a drag,
/// or for every other stroke whenever one is added.
#[test]
fn a_brush_strokes_shape_is_made_again_only_when_it_changes() {
    let (mut doc, id) = doc_with_rect();
    let set = |doc: &mut Document, change: &dyn Fn(&mut Stroke)| {
        if let NodeKind::Vector(v) = &mut doc.get_mut(id).unwrap().kind {
            let stroke = v
                .stroke
                .get_or_insert(Stroke::solid(LinearRgba::BLACK, 4.0));
            change(stroke);
        }
    };
    set(&mut doc, &|s| s.brush = Some(Brush::CALLIGRAPHIC));
    let mut scene = RenderScene::build(&doc).unwrap();
    doc.take_changes();
    let mut update = |doc: &mut Document| {
        let changes = doc.take_changes();
        scene.update(doc, &changes).unwrap();
        scene.items[0].brushed.clone().unwrap()
    };
    let first = update(&mut doc);

    doc.get_mut(id).unwrap().common.transform = Affine::translate((5.0, 5.0));
    assert!(Arc::ptr_eq(&first, &update(&mut doc)), "moved");
    set(&mut doc, &|s| s.color = LinearRgba::WHITE);
    assert!(Arc::ptr_eq(&first, &update(&mut doc)), "recoloured");
    let other = doc.insert_detached(Node::group("G"));
    let root = doc.root();
    doc.attach(other, root, 1).unwrap();
    assert!(Arc::ptr_eq(&first, &update(&mut doc)), "one more layer");

    set(&mut doc, &|s| s.width = 6.0);
    let wider = update(&mut doc);
    assert!(wider.bounding_box().width() > first.bounding_box().width() + 1.0);
    set(&mut doc, &|s| s.brush = Some(Brush::TAPERED));
    let tapered = update(&mut doc);
    assert_ne!(*wider, *tapered);
    if let NodeKind::Vector(v) = &mut doc.get_mut(id).unwrap().kind {
        v.path = Rect::new(0.0, 0.0, 50.0, 10.0).to_path(0.1);
    }
    assert_ne!(*tapered, *update(&mut doc));
}

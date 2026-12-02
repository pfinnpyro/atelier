use super::*;
use atelier_form::{Form, Markup, NewAnnot, Review, Value};
use atelier_raster::Point;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn viewer() -> Viewer {
    Viewer::blank(
        egui::Context::default(),
        Settings {
            check_updates: false,
            ocr: false,
            orient_on_open: false,
            ..Default::default()
        },
    )
}

pub(super) fn fixture(pages: usize) -> Vec<u8> {
    let content = "BT /Helv 12 Tf 20 75 Td (Atelier search fixture) Tj ET";
    let kids = (0..pages)
        .map(|n| format!("{} 0 R", n + 6))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /DA (/Helv 12 Tf 0 g) /DR << /Font << /Helv 3 0 R >> >> >> >>".into(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (Before) /Rect [10 150 190 175] /DA (/Helv 12 Tf 0 g) /F 4 /P 6 0 R >>".into(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    for n in 0..pages {
        let annots = if n == 0 { "/Annots [4 0 R]" } else { "" };
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /Helv 3 0 R >> >> /Contents 5 0 R {annots} >>"));
    }
    let mut data = b"%PDF-1.7\n".to_vec();
    let mut entries = String::new();
    for (i, object) in objects.iter().enumerate() {
        entries.push_str(&format!("{:010} 00000 n\r\n", data.len()));
        data.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = data.len();
    let size = objects.len() + 1;
    data.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f\r\n{entries}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    data
}

fn wait_for(mut poll: impl FnMut() -> bool) {
    let start = Instant::now();
    while !poll() {
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn benchmark_scan(pages: usize) -> Vec<u8> {
    use atelier_syntax::{Dict, Name, ObjRef, Object, Stream};

    let text_doc = Document::open(fixture(1)).unwrap();
    let mut text = text_doc.update();
    let content = b"BT /Helv 13 Tf 16 TL 20 167 Td (Atelier Scan Benchmark) Tj T* (Receive the first page.) Tj T* (Page rotation and text.) Tj T* (Search forms and invoices.) Tj T* (Check the scanned copy.) Tj T* (The quick brown fox.) Tj T* (Quarterly report 2026.) Tj ET";
    text.set(
        ObjRef::new(5, 0),
        Object::Stream(Stream {
            dict: Dict::new(),
            data: Arc::from(&content[..]),
        }),
    );
    let text_doc = Document::open(text.to_bytes().unwrap()).unwrap();
    let options = atelier_render::RenderOptions {
        scale: 2.5,
        annotations: false,
        ..Default::default()
    };
    let image = atelier_render::render_page(&text_doc, &text_doc.pages().unwrap()[0], &options)
        .unwrap()
        .pixmap;
    let scan = Document::open(fixture(pages)).unwrap();
    let mut update = scan.update();
    let mut image_dict = Dict::new();
    image_dict.insert("Subtype", Object::Name(Name::from("Image")));
    image_dict.insert("Width", Object::Integer(image.width() as i64));
    image_dict.insert("Height", Object::Integer(image.height() as i64));
    image_dict.insert("BitsPerComponent", Object::Integer(8));
    image_dict.insert("ColorSpace", Object::Name(Name::from("DeviceGray")));
    let image = update.add(Object::Stream(Stream {
        dict: image_dict,
        data: atelier_view::gray_of_rgba(image.data()).into(),
    }));
    update.set(
        ObjRef::new(5, 0),
        Object::Stream(Stream {
            dict: Dict::new(),
            data: Arc::from(&b"q 200 0 0 200 0 0 cm /Scan Do Q"[..]),
        }),
    );
    for (index, page) in scan.pages().unwrap().iter().enumerate() {
        let mut images = Dict::new();
        images.insert("Scan", Object::Reference(image));
        let mut resources = page.resources.clone();
        resources.insert("XObject", Object::Dict(images));
        let mut dict = page.dict.clone();
        dict.insert("Resources", Object::Dict(resources));
        dict.remove(b"Annots");
        if index < 3 {
            dict.insert("Rotate", Object::Integer(90 * (index as i64 + 1)));
        }
        update.set(page.obj_ref.unwrap(), Object::Dict(dict));
    }
    update.to_bytes().unwrap()
}

#[test]
#[ignore = "run explicitly to measure the viewer pipeline, optionally with pinned OCR models"]
fn measure_scan_pipeline() {
    let scratch = super::security_provider::Scratch::new().unwrap();
    let supplied = std::env::var_os("ATELIER_QA_OPEN_PDF").map(PathBuf::from);
    let path = supplied.clone().unwrap_or_else(|| {
        let path = scratch.0.join("Rotated scans.pdf");
        std::fs::write(&path, benchmark_scan(20)).unwrap();
        path
    });
    let models = std::env::var_os("ATELIER_QA_OCR_MODELS").map(PathBuf::from);
    if let Some(models) = &models {
        assert!(
            atelier_ocr::models::installed(models),
            "missing pinned OCR models"
        );
    }
    let ctx = egui::Context::default();
    let mut viewer = Viewer::initialize(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        Settings {
            check_updates: false,
            ocr: false,
            orient_on_open: true,
            ocr_workers: std::env::var("ATELIER_QA_OCR_WORKERS")
                .ok()
                .map_or(0, |value| value.parse().expect("OCR worker count")),
            ..Default::default()
        },
    );
    viewer.benchmark_ocr_models = models.clone();
    let start = Instant::now();
    viewer.open_path(&path);
    let mut loaded = None;
    let mut first = None;
    let mut sharp = std::array::from_fn::<_, 3, _>(|_| HashMap::new());
    let mut scan_started = None;
    let mut ocr_first = None;
    let mut last_ocr = None;
    let mut read = 0;
    let deadline = start + Duration::from_secs(120);
    let (finalized, orientation, finished) = loop {
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0))),
                ..Default::default()
            },
            |ui| viewer.window_ui(ui, None),
        );
        frame.textures_delta.clear();
        let elapsed = start.elapsed();
        if let Some(open) = &viewer.open {
            loaded.get_or_insert(elapsed);
            if open.tiles.page_tiles(0).next().is_some() {
                first.get_or_insert(elapsed);
            }
            if open.automatic_read_at.is_none() {
                scan_started.get_or_insert(elapsed);
            }
            let scale = super::scale_key(open.layout.zoom(), f64::from(ctx.pixels_per_point()));
            for (page, times) in sharp.iter_mut().enumerate().take(open.layout.page_count()) {
                if let Some(rect) = open.layout.page_rect(page) {
                    let expected: Vec<_> = atelier_view::tiles_at_scale(&open.layout, rect, scale)
                        .into_iter()
                        .filter(|(key, _)| key.page == page)
                        .collect();
                    if !expected.is_empty()
                        && expected.iter().all(|(key, _)| open.tiles.contains(key))
                    {
                        times.entry(open.session.rotation(page)).or_insert(elapsed);
                    }
                }
            }
            if models.is_some() {
                let recognized = open.ocr_texts.lock().unwrap();
                let available = recognized
                    .keys()
                    .filter(|page| open.text.contains_key(page))
                    .count();
                if available > read {
                    read = available;
                    ocr_first.get_or_insert(elapsed);
                    last_ocr = Some(elapsed);
                }
            }
            if scan_started.is_some() && open.orienting.is_none() {
                let rotations: Vec<_> = (0..open.layout.page_count().min(3))
                    .map(|page| open.session.rotation(page))
                    .collect();
                if first.is_some()
                    && rotations
                        .iter()
                        .enumerate()
                        .all(|(page, rotation)| sharp[page].contains_key(rotation))
                {
                    let orientation = open.benchmark_orientation[..rotations.len()]
                        .iter()
                        .map(|result| result.unwrap().duration_since(start))
                        .collect::<Vec<_>>();
                    break (rotations, orientation, elapsed);
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "scan pipeline stalled, first={first:?}, sharp={sharp:?}, OCR pages={read}, error={:?}",
            viewer.error
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let first = first.unwrap();
    let rendered: Vec<_> = finalized
        .iter()
        .enumerate()
        .map(|(page, rotation)| sharp[page][rotation])
        .collect();
    let first_three = *rendered.iter().chain(&orientation).max().unwrap();
    println!("Document ready: {:?}", loaded.unwrap());
    println!("First visible page tile: {first:?} (target 1 s)");
    println!("First sharp render at each final orientation: {rendered:?}, rotations {finalized:?}");
    println!(
        "First orientation results: {orientation:?}; all orientation work complete by {finished:?}"
    );
    println!("First three rendered and oriented: {first_three:?} (target 3 s)");
    if supplied.is_none() {
        assert_eq!(finalized, vec![0; 3], "synthetic scans should be upright");
    }
    let strict = std::env::var_os("ATELIER_QA_STRICT").is_some();
    if models.is_some() {
        let last = last_ocr.expect("no OCR text delivered");
        let first_ocr = ocr_first.unwrap();
        let work = (last - scan_started.unwrap()).as_secs_f64();
        let rate = read as f64 / work.max(0.001);
        println!(
            "First searchable scan: {first_ocr:?}; last: {last:?}; {read} pages, {rate:.2} pages/s (target 1 page/s)"
        );
        if supplied.is_none() {
            assert_eq!(read, 20, "every synthetic scan must become searchable");
        }
        if strict {
            assert!(rate >= 1.0, "OCR rate was {rate:.2} pages/s");
        }
    }
    if strict {
        assert!(
            first <= Duration::from_secs(1),
            "first visible page took {first:?}"
        );
        assert!(
            first_three <= Duration::from_secs(3),
            "first three rendered and oriented took {first_three:?}"
        );
    }
}

#[test]
fn saved_forms_comments_and_ink_reopen_and_render_independently() {
    let temp = super::security_provider::Scratch::new().unwrap();
    let path = temp.0.join("Review, résumé.pdf");
    let mut viewer = viewer();
    viewer.open_bytes(fixture(1), "Fixture.pdf".into(), None);
    write_replacing(&path, viewer.open.as_ref().unwrap().doc.data()).unwrap();
    let open = viewer.open.as_mut().unwrap();
    open.path = Some(path.clone());
    open.session
        .set(0, Value::Text("Recovered field value".into()));
    open.session.add_annot(
        0,
        NewAnnot {
            markup: Markup::Note {
                at: Point::new(150.0, 120.0),
                review: Review {
                    text: "Review comment".into(),
                    author: "Reviewer".into(),
                    subject: "QA".into(),
                    created: "D:20261124120000Z".into(),
                    modified: "D:20261124120000Z".into(),
                    state: None,
                },
            },
            color: [1.0, 0.5, 0.0],
        },
    );
    open.session.add_annot(
        0,
        NewAnnot {
            markup: Markup::Ink {
                strokes: vec![vec![Point::new(20.0, 35.0), Point::new(120.0, 35.0)]],
                width: 6.0,
            },
            color: [0.0, 0.0, 1.0],
        },
    );
    assert!(viewer.try_rebuild(&HashSet::from([0]), false));
    viewer.save(SaveTo::Overwrite);
    wait_for(|| {
        viewer.finish_saves();
        viewer.saving == 0
    });
    assert!(viewer.error.is_none(), "{:?}", viewer.error);
    assert!(!viewer.is_dirty());
    let reopened = Document::open(std::fs::read(&path).unwrap()).unwrap();
    let form = Form::load(&reopened).unwrap().unwrap();
    assert_eq!(form.fields[0].value.display(), "Recovered field value");
    let page = &reopened.pages().unwrap()[0];
    let annots = reopened.get_key(&page.dict, b"Annots").unwrap();
    let atelier_syntax::Object::Array(annots) = annots else {
        panic!("missing annotations")
    };
    assert_eq!(annots.len(), 3);
    let note = reopened.resolve_dict(&annots[1]).unwrap();
    assert_eq!(
        note.get(b"Contents")
            .unwrap()
            .as_string()
            .unwrap()
            .to_text(),
        "Review comment"
    );

    if reader_available("pdftotext") {
        let text = reader_output(Command::new("pdftotext").arg(&path).arg("-")).unwrap();
        assert!(
            text.status.success(),
            "{}",
            String::from_utf8_lossy(&text.stderr)
        );
        assert!(String::from_utf8_lossy(&text.stdout).contains("Recovered field value"));
    }
    let preview = temp.0.join("preview");
    let poppler = reader_available("pdftoppm");
    if poppler {
        let raster = reader_output(
            Command::new("pdftoppm")
                .args(["-r", "72", "-png", "-singlefile"])
                .arg(&path)
                .arg(&preview),
        )
        .unwrap();
        assert!(
            raster.status.success(),
            "{}",
            String::from_utf8_lossy(&raster.stderr)
        );
    } else if cfg!(windows) && std::env::var_os("ATELIER_QA_WINDOWS_PDF").is_some() {
        render_with_windows_pdf(&path, &preview.with_extension("png"));
    }
    if preview.with_extension("png").exists() {
        let pixels = image::open(preview.with_extension("png"))
            .unwrap()
            .to_rgb8();
        let [r, g, b] = pixels.get_pixel(60, 165).0;
        assert!(r < 40 && g < 40 && b > 220, "ink pixel was {r}, {g}, {b}");
        assert!(
            (56..130)
                .any(|x| (26..50).any(|y| { pixels.get_pixel(x, y).0.iter().all(|v| *v < 180) })),
            "rendered field still has the original short value"
        );
        if poppler {
            assert!(
                (150..170).any(|x| (80..100).any(|y| {
                    let [r, g, b] = pixels.get_pixel(x, y).0;
                    r > 150 && b < 100 && g < 220
                })),
                "rendered comment icon is missing"
            );
        }
    }
}

fn reader_available(tool: &str) -> bool {
    reader_output(Command::new(tool).arg("-v")).is_ok_and(|run| run.status.success())
}

fn reader_output(command: &mut Command) -> std::io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "PDF reader timed out",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output()
}

fn render_with_windows_pdf(path: &Path, output: &Path) {
    let script = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$fileType = [Windows.Storage.StorageFile,Windows.Storage,ContentType=WindowsRuntime]
$docType = [Windows.Data.Pdf.PdfDocument,Windows.Data.Pdf,ContentType=WindowsRuntime]
$stream = [Windows.Storage.Streams.InMemoryRandomAccessStream,Windows.Storage.Streams,ContentType=WindowsRuntime]::new()
$extensions = [System.WindowsRuntimeSystemExtensions]
$genericTask = $extensions.GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetParameters().Count -eq 1 -and
    $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
}
function Await-Result($operation, $type) {
    $genericTask.MakeGenericMethod($type).Invoke($null, @($operation)).GetAwaiter().GetResult()
}
$file = Await-Result ($fileType::GetFileFromPathAsync($env:ATELIER_QA_PDF)) $fileType
$pdf = Await-Result ($docType::LoadFromFileAsync($file)) $docType
if ($pdf.PageCount -ne 1) { throw 'Expected one page' }
$page = $pdf.GetPage(0)
$options = [Windows.Data.Pdf.PdfPageRenderOptions,Windows.Data.Pdf,ContentType=WindowsRuntime]::new()
$options.DestinationWidth = 200
$options.DestinationHeight = 200
$options.BitmapEncoderId = [Windows.Graphics.Imaging.BitmapEncoder,Windows.Graphics.Imaging,ContentType=WindowsRuntime]::PngEncoderId
$actionTask = $extensions.GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and !$_.IsGenericMethod -and $_.GetParameters().Count -eq 1
}
$actionTask.Invoke($null, @($page.RenderToStreamAsync($stream, $options))).GetAwaiter().GetResult()
$stream.Seek(0)
$inputStream = [System.IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($stream)
$output = [IO.File]::Create($env:ATELIER_QA_PREVIEW)
try { $inputStream.CopyTo($output) } finally { $output.Dispose(); $inputStream.Dispose(); $page.Dispose() }
"#;
    let render = reader_output(
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("ATELIER_QA_PDF", path)
            .env("ATELIER_QA_PREVIEW", output),
    )
    .unwrap();
    assert!(
        render.status.success(),
        "{}",
        String::from_utf8_lossy(&render.stderr)
    );
}

#[test]
fn reopening_restores_page_and_zoom_after_switching_tabs() {
    let temp = super::security_provider::Scratch::new().unwrap();
    let path = temp.0.join("Three pages.pdf");
    std::fs::write(&path, fixture(3)).unwrap();
    let mut viewer = viewer();
    viewer.open_bytes(fixture(3), "Three pages.pdf".into(), None);
    viewer.open.as_mut().unwrap().path = Some(path.clone());
    viewer.zoom_mode = ZoomMode::Custom;
    viewer.set_zoom(3.0, Vec2::ZERO);
    viewer.go_to_page(1);
    viewer.offset = viewer.scroll_to.take().unwrap();
    viewer.open_bytes(fixture(1), "Other.pdf".into(), None);
    viewer.request_close_tab(0);
    #[cfg(target_os = "macos")]
    viewer.run_command(crate::commands::Command::ReopenClosedTab);
    #[cfg(not(target_os = "macos"))]
    {
        let ctx = viewer.ctx.clone();
        let modifiers = egui::Modifiers::COMMAND | egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::T,
                    physical_key: Some(Key::T),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |_| viewer.tab_keys(&ctx),
        );
        output.textures_delta.clear();
    }
    wait_for(|| {
        viewer.finish_loads();
        viewer.loading == 0
    });
    assert_eq!(
        viewer.open.as_ref().unwrap().path.as_deref(),
        Some(path.as_path())
    );
    assert_eq!(viewer.zoom_mode, ZoomMode::Custom);
    assert!((viewer.zoom() - 3.0).abs() < f64::EPSILON);
    let restored = viewer.scroll_to.unwrap();
    assert_eq!(
        viewer
            .open
            .as_ref()
            .unwrap()
            .layout
            .page_at_y(f64::from(restored.y + viewer.view_size.y / 2.0)),
        1
    );
}

#[test]
fn save_as_changes_the_file_path_and_moving_the_tab_preserves_it() {
    let temp = super::security_provider::Scratch::new().unwrap();
    let original = temp.0.join("Original.pdf");
    let target = temp.0.join("Saved, résumé.pdf");
    let mut first = viewer();
    let data = fixture(1);
    std::fs::write(&original, &data).unwrap();
    first.open_bytes(data.clone(), "Original.pdf".into(), None);
    first.open.as_mut().unwrap().path = Some(original.clone());
    first
        .open
        .as_mut()
        .unwrap()
        .session
        .set(0, Value::Text("Saved as".into()));
    assert!(first.try_rebuild(&HashSet::from([0]), false));
    first.write_save(target.clone(), SaveTo::As, None);
    wait_for(|| {
        first.finish_saves();
        first.saving == 0
    });
    assert!(first.error.is_none(), "{:?}", first.error);
    assert_eq!(std::fs::read(original).unwrap(), data);
    let parked = first.take_tab(0).unwrap();
    let mut second = viewer();
    second.adopt(vec![parked], 0);
    assert_eq!(
        second.open.as_ref().unwrap().path.as_deref(),
        Some(target.as_path())
    );
    #[cfg(windows)]
    assert!(second.command_enabled(crate::commands::Command::ShowInExplorer));
    let saved = Document::open(std::fs::read(target).unwrap()).unwrap();
    assert_eq!(
        Form::load(&saved).unwrap().unwrap().fields[0]
            .value
            .display(),
        "Saved as"
    );
}

#[test]
fn rapid_tab_switches_cancel_large_search_and_keep_final_results() {
    let mut viewer = viewer();
    let data = fixture(2500);
    let start = Instant::now();
    viewer.open_bytes(data, "Large.pdf".into(), None);
    let open = viewer.open.as_ref().unwrap();
    let page = &open.doc.pages().unwrap()[0];
    atelier_render::render_page(&open.doc, page, &atelier_render::RenderOptions::default())
        .unwrap();
    eprintln!(
        "2500-page fixture, open through first CPU raster: {:?}",
        start.elapsed()
    );
    viewer.open_bytes(fixture(1), "Small.pdf".into(), None);
    for _ in 0..12 {
        viewer.switch_to(0);
        viewer.start_search("Atelier".into());
        viewer.switch_to(1);
        viewer.start_search("missing".into());
    }
    viewer.start_search("search fixture".into());
    wait_for(|| {
        viewer.receive();
        viewer.search.done
    });
    assert_eq!(viewer.search.query, "search fixture");
    assert_eq!(viewer.search.hits.len(), 1);
    assert_eq!(viewer.search.hits[0].page, 0);
    assert_eq!(viewer.search.pages_done, 1);
}

#[test]
fn subsequent_changes_group_forms_and_annotations_and_show_unknown_objects() {
    let base = Document::open(fixture(1)).unwrap();
    let prepared = base.prepare_signature("Fixture signer", 1024).unwrap();
    let signed = Arc::new(Document::open(prepared.finish(&[0x30, 1, 0]).unwrap()).unwrap());
    let mut edits = Session::new(signed.clone());
    edits.set(0, Value::Text("Later update".into()));
    edits.add_annot(
        0,
        NewAnnot {
            markup: Markup::Ink {
                strokes: vec![vec![Point::new(3.0, 3.0), Point::new(20.0, 20.0)]],
                width: 2.0,
            },
            color: [1.0, 0.0, 0.0],
        },
    );
    let changed = edits.build().unwrap().doc;
    let report = changed.changes_since_signed_revision(signed.data().len());
    let revision = &report.as_ref().as_ref().unwrap().revisions[0];
    let summary = revision.classification();
    assert_eq!(summary.form_updates, 1);
    assert_eq!(summary.annotation_updates, 1);
    assert!(summary.unclassified_objects > 0);
}

pub(super) fn toolbar_control_bounds(output: &egui::FullOutput) -> HashMap<String, Rect> {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            let label = match node.role() {
                egui::Role::TextInput
                    if !matches!(node.label(), Some("Document editor" | "Table cell editor")) =>
                {
                    "Zoom field"
                }
                egui::Role::SpinButton => "Stroke width",
                egui::Role::ComboBox | egui::Role::Label => node.value()?,
                _ => node.label()?,
            };
            let rect = node.bounds()?;
            Some((
                label.to_owned(),
                Rect::from_min_max(
                    egui::pos2(rect.x0 as f32, rect.y0 as f32),
                    egui::pos2(rect.x1 as f32, rect.y1 as f32),
                ),
            ))
        })
        .collect()
}

pub(super) fn toolbar_click(pos: Pos2) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
        Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
    ]
}

#[test]
fn annotation_and_redaction_controls_fit_at_narrow_widths() {
    let mut viewer = viewer();
    let ctx = viewer.ctx.clone();
    ctx.enable_accesskit();
    controls::style(&ctx);
    viewer.open_bytes(fixture(1), "Editing.pdf".into(), None);
    viewer
        .annotate
        .use_signature(vec![vec![Point::new(0.0, 0.0), Point::new(1.0, 0.4)]]);

    let inks = ["Blue ink", "Black ink", "Red ink", "Green ink"];
    for (width, scale) in [(800.0, 2.0), (420.0, 1.25), (320.0, 1.5), (280.0, 2.0)] {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 500.0));
        let draw = |viewer: &mut Viewer, events| {
            let mut input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let mut available = 0.0;
            let mut output = ctx.run_ui(input, |ui| {
                viewer.redaction_bar(ui);
                viewer.tool_bar(ui);
                available = ui.available_height();
            });
            output.textures_delta.clear();
            assert!(available >= 320.0, "document area {available} at {width}pt");
            toolbar_control_bounds(&output)
        };
        let assert_fit = |bounds: &HashMap<String, Rect>, labels: &[&str]| {
            for (i, label) in labels.iter().enumerate() {
                let rect = *bounds
                    .get(*label)
                    .unwrap_or_else(|| panic!("missing {label} at {width}pt"));
                assert!(
                    screen.expand(0.5).contains_rect(rect),
                    "{label} {rect:?} at {width}pt"
                );
                for other in &labels[..i] {
                    let overlap = rect.intersect(bounds[*other]);
                    assert!(
                        overlap.width() <= 0.5 || overlap.height() <= 0.5,
                        "{label} overlaps {other} at {width}pt"
                    );
                }
            }
        };

        viewer.set_tool(annotate::Tool::Note);
        let note = draw(&mut viewer, vec![]);
        assert_fit(&note, &["Comment: click where it goes.", "Done"]);
        draw(&mut viewer, toolbar_click(note["Done"].center()));
        assert_eq!(viewer.annotate.tool, annotate::Tool::Select);

        viewer.set_tool(annotate::Tool::Sign);
        let signature = draw(&mut viewer, vec![]);
        let mut labels = vec![
            "Sign: click where your signature goes.",
            "Draw a new signature…",
            "Done",
        ];
        labels.extend(inks);
        assert_fit(&signature, &labels);

        viewer.set_tool(annotate::Tool::Draw);
        let drawing = draw(&mut viewer, vec![]);
        let mut labels = vec![
            "Draw",
            "Erase strokes",
            "Erase last stroke",
            "Clear drawing",
            "Stroke width",
            "Done",
        ];
        labels.extend(inks);
        assert_fit(&drawing, &labels);
        for ink in inks {
            assert!((drawing[ink].center().y - drawing[inks[0]].center().y).abs() <= 0.5);
        }

        viewer.open_redaction();
        assert_eq!(viewer.annotate.tool, annotate::Tool::Select);
        viewer.run_command(crate::commands::Command::Draw);
        assert_eq!(viewer.annotate.tool, annotate::Tool::Select);
        let redact = draw(&mut viewer, vec![]);
        let redaction = [
            "Redaction",
            "Area",
            "Text",
            "Image",
            "Table cells",
            "Find text…",
            "No selections",
            "Undo mark",
            "Preserve text and vectors",
            "Export copy…",
            "Exit redaction",
        ];
        assert_fit(&redact, &redaction);
        draw(
            &mut viewer,
            toolbar_click(redact["Preserve text and vectors"].center()),
        );
        let modes = draw(&mut viewer, vec![]);
        assert_fit(&modes, &["Export page images"]);
        draw(
            &mut viewer,
            toolbar_click(modes["Export page images"].center()),
        );
        let raster = draw(&mut viewer, vec![]);
        let mut redaction = redaction;
        *redaction
            .iter_mut()
            .find(|label| **label == "Preserve text and vectors")
            .unwrap() = "Export page images";
        assert_fit(&raster, &redaction);
        draw(
            &mut viewer,
            toolbar_click(raster["Exit redaction"].center()),
        );
        assert!(viewer.redaction.is_none());
    }
}

#[test]
fn toolbar_controls_fit_without_overlap_in_narrow_scaled_windows() {
    use crate::chrome::ToolbarChrome;
    use crate::settings::{ButtonDisplay, MenuDisplay};

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut viewer = Viewer::initialize(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        Settings {
            check_updates: false,
            ocr: false,
            orient_on_open: false,
            ..Default::default()
        },
    );
    for title in ["First document.pdf", "Second document with a long name.pdf"] {
        viewer.open_bytes(fixture(1), title.into(), None);
    }
    viewer.error = Some("Problem fixture".into());
    viewer.notice = Some("Notice fixture".into());
    viewer
        .open
        .as_mut()
        .unwrap()
        .warnings
        .insert("Warning fixture".into());

    let window_buttons = ["Minimize window", "Maximize window", "Close window"];
    let document_buttons = [
        "Page pictures and outline",
        "Open",
        "Recent files",
        "Save",
        "Save options",
        "Zoom out",
        "Zoom field",
        "Zoom in",
        "Fit width",
        "Fit page",
        "Side by side",
        "Organize",
        "Inspector sidebar",
        "Toggle comments pane",
        "Problem",
        "Notice",
        "⚠ 1",
    ];
    let menu_buttons = ["File", "Edit", "View", "Go", "Tools", "Help", "Atelier"];
    for chrome in [
        ToolbarChrome::Windows,
        ToolbarChrome::Mac {
            traffic_light_width: 78.0,
        },
        ToolbarChrome::Native,
    ] {
        for style in [
            ButtonDisplay::IconAndText,
            ButtonDisplay::TextOnly,
            ButtonDisplay::IconOnly,
        ] {
            viewer.settings.toolbar_display.fill(style);
            for (menu, expanded) in [
                (MenuDisplay::Button, false),
                (MenuDisplay::Expandable, false),
                (MenuDisplay::Expandable, true),
                (MenuDisplay::TopBar, false),
            ] {
                for (width, scale) in [
                    (1100.0, 1.0),
                    (800.0, 1.0),
                    (450.0, 1.25),
                    (400.0, 1.25),
                    (320.0, 1.5),
                    (280.0, 2.0),
                ] {
                    let case = format!("{chrome:?} at {width}pt for {menu:?}/{style:?}");
                    viewer.menu_expanded = expanded;
                    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 460.0));
                    let mut input = egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    };
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(scale);
                    let mut toolbar = Rect::NOTHING;
                    let mut output = ctx.run_ui(input, |ui| {
                        toolbar = egui::Panel::top("toolbar")
                            .show(ui, |ui| viewer.toolbar_with_chrome(ui, chrome, menu))
                            .response
                            .rect;
                        viewer.tab_bar(ui);
                        let min_height = if menu == MenuDisplay::Button {
                            200.0
                        } else {
                            150.0
                        };
                        assert!(
                            ui.available_height() >= min_height,
                            "document area for {case}"
                        );
                        assert!((ui.ctx().pixels_per_point() - scale).abs() < f32::EPSILON);
                    });
                    output.textures_delta.clear();
                    let bounds = toolbar_control_bounds(&output);

                    let mut expected = Vec::new();
                    match (menu, expanded) {
                        (MenuDisplay::Button, _) => expected.push("Menu"),
                        (MenuDisplay::Expandable, false) => expected.push("Expand menu"),
                        (MenuDisplay::Expandable, true) => expected.push("Collapse menu"),
                        (MenuDisplay::TopBar, _) => {}
                    }
                    if expanded || menu == MenuDisplay::TopBar {
                        expected.extend(menu_buttons);
                    }
                    if !expanded {
                        expected.extend(document_buttons);
                        assert!(bounds["Zoom field"].width() >= 53.0);
                    }
                    if matches!(chrome, ToolbarChrome::Windows) {
                        expected.extend(window_buttons);
                        assert!(bounds["Close window"].top() < toolbar.top() + 8.0);
                        assert!(bounds["Close window"].right() > toolbar.right() - 12.0);
                        for pair in window_buttons.windows(2) {
                            assert_eq!(bounds[pair[0]].center().y, bounds[pair[1]].center().y);
                            assert!(bounds[pair[0]].right() < bounds[pair[1]].left());
                        }
                    }
                    if let ToolbarChrome::Mac {
                        traffic_light_width,
                    } = chrome
                    {
                        let first = expected[0];
                        assert!(bounds[first].left() >= toolbar.left() + traffic_light_width);
                    }
                    let visible = screen.intersect(toolbar).expand(0.5);
                    for (i, label) in expected.iter().enumerate() {
                        let rect = bounds
                            .get(*label)
                            .unwrap_or_else(|| panic!("missing {label} for {case}"));
                        assert!(
                            visible.contains_rect(*rect),
                            "{label} {rect:?} outside {visible:?} for {case}"
                        );
                        for other in &expected[..i] {
                            let overlap = rect.intersect(bounds[*other]);
                            assert!(
                                overlap.width() <= 0.5 || overlap.height() <= 0.5,
                                "{label} overlaps {other} for {case}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn window_buttons_send_commands_after_toolbar_reflow() {
    use crate::chrome::ToolbarChrome;
    use crate::settings::MenuDisplay;

    let mut viewer = viewer();
    let ctx = viewer.ctx.clone();
    ctx.enable_accesskit();
    controls::style(&ctx);
    for width in [800.0, 320.0] {
        for (label, maximized, command) in [
            ("Minimize window", false, ViewportCommand::Minimized(true)),
            ("Maximize window", false, ViewportCommand::Maximized(true)),
            ("Restore window", true, ViewportCommand::Maximized(false)),
            ("Close window", false, ViewportCommand::Close),
        ] {
            let mut draw = |events| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 460.0))),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .maximized = Some(maximized);
                let mut output = ctx.run_ui(input, |ui| {
                    egui::Panel::top("toolbar").show(ui, |ui| {
                        viewer.toolbar_with_chrome(ui, ToolbarChrome::Windows, MenuDisplay::Button);
                    });
                });
                output.textures_delta.clear();
                output
            };
            let bounds = toolbar_control_bounds(&draw(Vec::new()));
            let output = draw(toolbar_click(bounds[label].center()));
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&command),
                "{label} at {width}pt"
            );
        }
    }
}

#[test]
fn menu_layouts_keep_the_expected_controls_in_each_row() {
    use crate::chrome::ToolbarChrome;
    use crate::settings::MenuDisplay;

    fn draw(viewer: &mut Viewer, events: Vec<Event>) -> HashMap<String, Pos2> {
        let ctx = viewer.ctx.clone();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(850.0, 600.0))),
                events,
                ..Default::default()
            },
            |ui| {
                viewer.toolbar_with_chrome(ui, ToolbarChrome::Windows, viewer.settings.menu_display)
            },
        );
        output.textures_delta.clear();
        toolbar_control_bounds(&output)
            .into_iter()
            .map(|(label, rect)| (label, rect.center()))
            .collect()
    }

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut viewer = Viewer::initialize(
        &eframe::CreationContext::_new_kittest(ctx),
        Settings {
            check_updates: false,
            ..Default::default()
        },
    );
    let initial = draw(&mut viewer, Vec::new());
    assert!(initial.contains_key("Menu") && initial.contains_key("Open"));
    assert!(!initial.contains_key("File"));
    viewer.settings.menu_display = MenuDisplay::Expandable;
    let closed = draw(&mut viewer, Vec::new());
    draw(&mut viewer, toolbar_click(closed["Expand menu"]));
    let expanded = draw(&mut viewer, Vec::new());
    assert!(expanded.contains_key("File"));
    assert!(!expanded.contains_key("Open"));
    assert!((expanded["Close window"].y - expanded["File"].y).abs() < 2.0);
    draw(&mut viewer, toolbar_click(expanded["Collapse menu"]));
    let collapsed = draw(&mut viewer, Vec::new());
    assert!(collapsed.contains_key("Open") && !collapsed.contains_key("File"));

    viewer.settings.menu_display = MenuDisplay::TopBar;
    let top = draw(&mut viewer, Vec::new());
    assert!(top["File"].y < top["Open"].y);
    assert!((top["Close window"].y - top["File"].y).abs() < 2.0);
    draw(&mut viewer, toolbar_click(top["File"]));
    let file_menu = draw(&mut viewer, Vec::new());
    assert!(file_menu.contains_key("Open Recent"));
}

#[cfg(windows)]
#[test]
fn explorer_paths_handle_recent_file_prefixes_without_losing_unicode() {
    use super::commands::explorer_path;

    for (path, expected) in [
        (
            r"\\?\C:\My Docs\Review, résumé.pdf",
            r"C:\My Docs\Review, résumé.pdf",
        ),
        (
            r"\\?\UNC\server\Share\Review, résumé.pdf",
            r"\\server\Share\Review, résumé.pdf",
        ),
    ] {
        assert_eq!(
            explorer_path(Path::new(path)),
            std::ffi::OsStr::new(expected)
        );
    }
}

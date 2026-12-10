//! Temporary: mutation runs over the metafile reader, chart drawing and
//! the .doc pipeline. Run with ATELIER_FUZZ set to the testing folder.

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(r: &mut Rng, d: &mut Vec<u8>, region: std::ops::Range<usize>) {
    let region = region.start.min(d.len())..region.end.min(d.len());
    if region.is_empty() {
        return;
    }
    for _ in 0..=r.below(8) {
        let i = region.start + r.below(region.len());
        match r.below(6) {
            0 => d[i] = r.next() as u8,
            1 => d[i] ^= 1 << r.below(8),
            2 => d[i] = [0, 0xff, 0x7f, 0x80][r.below(4)],
            3 if i + 4 <= d.len() => {
                let v: u32 = [0, u32::MAX, 0x7fff_ffff, 0x8000_0000, 1 << 20, 3][r.below(6)];
                d[i..i + 4].copy_from_slice(&v.to_le_bytes());
            }
            4 if i + 4 <= d.len() => {
                let j = region.start + r.below(region.len());
                if j + 4 <= d.len() {
                    let v: [u8; 4] = d[j..j + 4].try_into().unwrap();
                    d[i..i + 4].copy_from_slice(&v);
                }
            }
            _ => d[i] = d[i].wrapping_add(1),
        }
    }
}

fn timed<T>(what: &str, n: usize, f: impl FnOnce() -> T) -> Option<T> {
    let t = std::time::Instant::now();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    let ms = t.elapsed().as_millis();
    if ms > 3000 {
        eprintln!("SLOW {what} #{n}: {ms} ms");
    }
    match r {
        Ok(v) => Some(v),
        Err(_) => {
            eprintln!("PANIC {what} #{n}");
            None
        }
    }
}

#[test]
fn fuzz() {
    let Ok(dir) = std::env::var("ATELIER_FUZZ") else { return };
    let dir = std::path::Path::new(&dir);
    let iters: usize = std::env::var("ATELIER_FUZZ_ITERS").ok().and_then(|v| v.parse().ok()).unwrap_or(20_000);
    let seed: u64 = std::env::var("ATELIER_FUZZ_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(7);
    let mut r = Rng(seed | 1);
    let emf = std::fs::read(dir.join("generated/chart.emf")).unwrap();
    // A chart drawn here, as a second EMF to mutate.
    let xml = std::fs::read(dir.join("generated/chart1.xml")).unwrap();
    let space = crate::xml::parse(&xml).unwrap();
    let ours = crate::chart::draw(&space, 400.0, 250.0).ok().unwrap().emf;
    for n in 0..iters {
        let mut d = if n % 2 == 0 { emf.clone() } else { ours.clone() };
        let len = d.len();
        mutate(&mut r, &mut d, 0..len);
        if r.below(10) == 0 {
            d.truncate(r.below(len));
        }
        timed("metafile", n, || crate::metafile::read(&d));
    }
    eprintln!("metafile done");
    let text = String::from_utf8_lossy(&xml).into_owned();
    let words = ["0", "-1", "1e308", "-1e308", "NaN", "inf", "99999999999", "", "bar", "col", "stacked", "percentStacked", "pieChart", "lineChart", "100000", "-5"];
    for n in 0..iters {
        let mut t = text.clone();
        for _ in 0..=r.below(6) {
            // Swap a quoted value or a number between tags.
            let quotes: Vec<usize> = t.match_indices("val=\"").map(|(i, _)| i + 5).collect();
            let tags: Vec<usize> = t.match_indices("<c:v>").map(|(i, _)| i + 5).collect();
            let all = if r.below(2) == 0 { quotes } else { tags };
            if all.is_empty() {
                break;
            }
            let at = all[r.below(all.len())];
            let end = t[at..].find(['"', '<']).map_or(t.len(), |e| at + e);
            t.replace_range(at..end, words[r.below(words.len())]);
        }
        if r.below(8) == 0 {
            t = t.replace("barChart", ["pieChart", "lineChart", "areaChart", "scatterChart", "doughnutChart"][r.below(5)]);
        }
        let Ok(node) = crate::xml::parse(t.as_bytes()) else { continue };
        let w = [0.0, 1.0, 50.0, 400.0, 1e9, f64::NAN][r.below(6)];
        let h = [0.0, 1.0, 30.0, 250.0, 1e9, f64::NAN][r.below(6)];
        if let Some(Ok(d)) = timed("chart", n, || crate::chart::draw(&node, w, h)) {
            if crate::metafile::read(&d.emf).is_none() {
                eprintln!("BAD chart EMF did not read back #{n}");
            }
        }
    }
    eprintln!("chart done");
    let doc = std::fs::read(dir.join("file-sample_1MB.doc")).unwrap();
    for n in 0..iters / 40 {
        let mut d = doc.clone();
        // Mostly the chart's picture, sometimes anywhere.
        let region = if r.below(4) == 0 { 0..d.len() } else { 16426 + 512..17824 + 512 };
        mutate(&mut r, &mut d, region);
        timed("doc", n, || crate::to_pdf(&d));
    }
    eprintln!("doc done");
}

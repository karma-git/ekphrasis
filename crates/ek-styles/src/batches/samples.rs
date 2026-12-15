//! Pick a small, reproducible spread of exposures, tonal distributions and shapes.
use super::BatchItem;
use ek_core::store::Root;
use ek_core::Result;

fn signature(root: &Root, item: &BatchItem) -> Result<[f64; 10]> {
    let path = root.photo_dir(&item.pid)?.join(&item.base_file);
    let image = ek_imaging::preview::open_image(&path)?;
    let mut features = [0.; 10];
    features[1] = (image.width() as f64 / image.height() as f64)
        .log2()
        .clamp(-2., 2.)
        / 4.;
    let small = image.thumbnail(96, 96).into_luma8();
    let count = small.len() as f64;
    for &y in small.as_raw() {
        features[0] += y as f64 / (255. * count);
        features[2 + y as usize / 32] += 1. / count;
    }
    Ok(features)
}

fn distance(a: &[f64; 10], b: &[f64; 10]) -> f64 {
    let histogram: f64 = a[2..].iter().zip(&b[2..]).map(|(x, y)| (x - y).abs()).sum();
    (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + histogram / 4.
}

/// Start at the darkest frame, then maximize distance to the nearest selected
/// frame. A missing original should prevent approval of an unrepresentative set.
pub(super) fn select(root: &Root, items: &mut [BatchItem]) -> Result<()> {
    let features = items
        .iter()
        .map(|item| signature(root, item))
        .collect::<Result<Vec<_>>>()?;
    let count = (items.len().div_ceil(10) + 2).min(5).min(items.len());
    let mut distances: Vec<_> = features.iter().map(|f| -f[0]).collect();
    for round in 0..count {
        let index = distances
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        items[index].sample = true;
        for (i, d) in distances.iter_mut().enumerate() {
            if items[i].sample {
                *d = f64::NEG_INFINITY;
            } else {
                let separation = distance(&features[index], &features[i]);
                *d = if round == 0 {
                    separation
                } else {
                    d.min(separation)
                };
            }
        }
    }
    Ok(())
}

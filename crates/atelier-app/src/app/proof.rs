//! Proofs: pages printed the way a press would print them, so an office
//! printer shows what will happen to colours on press. The page's RGB is
//! separated into process inks, the inks are printed in simulation (a
//! typical coated press, or a CMYK output profile the person chooses), and
//! the result goes to the printer, optionally on simulated paper.

use std::sync::Arc;

use atelier_color::{Intent, Profile, ProfileSpace, Sampled, cmyk_to_srgb};

/// What a proof simulates.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Simulation {
    #[default]
    Off,
    /// Process inks on coated paper, as Atelier shows DeviceCMYK.
    Press,
    /// A CMYK output profile (ICC) the person chose.
    Profile { name: String, data: Arc<Vec<u8>> },
}

/// The proof settings on the Advanced tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proof {
    pub simulate: Simulation,
    /// Paper of this colour instead of white.
    pub paper: Option<[u8; 3]>,
}

/// Total ink a press lays down at most, as a fraction (300 per cent).
const INK_LIMIT: f32 = 3.0;
/// Grid points per channel of the sampled conversion.
const GRID: usize = 33;

/// RGB to process inks, the way a simple separation does it: grey
/// component replaced with black, total ink limited.
pub fn separate(rgb: [f32; 3]) -> [f32; 4] {
    let [c, m, y] = rgb.map(|v| 1.0 - v.clamp(0.0, 1.0));
    let k = c.min(m).min(y);
    if k >= 0.999 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let mut cmy = [c, m, y].map(|v| (v - k) / (1.0 - k));
    let total = cmy.iter().sum::<f32>() + k;
    if total > INK_LIMIT {
        let room = (INK_LIMIT - k).max(0.0);
        let sum: f32 = cmy.iter().sum();
        if sum > 0.0 {
            cmy = cmy.map(|v| v * room / sum);
        }
    }
    [cmy[0], cmy[1], cmy[2], k]
}

/// A proof ready to run over pixels.
#[derive(Debug)]
pub struct Prepared {
    grid: Option<Sampled>,
    paper: [f32; 3],
}

impl Proof {
    pub fn active(&self) -> bool {
        self.simulate != Simulation::Off || self.paper.is_some()
    }

    /// Readies the conversion, or says why the chosen profile cannot be
    /// used. None when there is nothing to simulate.
    pub fn prepare(&self) -> Result<Option<Arc<Prepared>>, String> {
        if !self.active() {
            return Ok(None);
        }
        let grid = match &self.simulate {
            Simulation::Off => None,
            Simulation::Press => Sampled::new(3, GRID, |x| {
                let [c, m, y, k] = separate([x[0], x[1], x[2]]);
                cmyk_to_srgb(c, m, y, k)
            }),
            Simulation::Profile { name, data } => {
                let profile = Profile::parse(data, Intent::RelativeColorimetric)
                    .ok_or_else(|| format!("“{name}” is not an ICC profile Atelier can read."))?;
                if profile.space != ProfileSpace::Cmyk {
                    return Err(format!(
                        "“{name}” is not a CMYK output profile. A press proof needs the \
                         profile of the press or printer it imitates."
                    ));
                }
                Sampled::new(3, GRID, |x| profile.to_srgb(&separate([x[0], x[1], x[2]])))
            }
        };
        let paper = self.paper.unwrap_or([255; 3]).map(|v| f32::from(v) / 255.0);
        Ok(Some(Arc::new(Prepared { grid, paper })))
    }
}

impl Prepared {
    /// Converts premultiplied RGBA pixels in place, onto the paper: the
    /// result is opaque.
    pub fn apply(&self, rgba: &mut [u8]) {
        for p in rgba.as_chunks_mut::<4>().0 {
            // Over white first: what shows where nothing is drawn is paper.
            let white = 255 - u32::from(p[3]);
            let rgb = [0, 1, 2].map(|i| ((u32::from(p[i]) + white).min(255)) as f32 / 255.0);
            let out = match &self.grid {
                Some(g) => g.eval(&rgb),
                None => rgb,
            };
            for i in 0..3 {
                let v = out[i].clamp(0.0, 1.0) * self.paper[i];
                p[i] = (v * 255.0).round() as u8;
            }
            p[3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_into_inks() {
        assert_eq!(separate([1.0, 1.0, 1.0]), [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(separate([0.0, 0.0, 0.0]), [0.0, 0.0, 0.0, 1.0]);
        // Pure red: magenta and yellow, no cyan or black.
        assert_eq!(separate([1.0, 0.0, 0.0]), [0.0, 1.0, 1.0, 0.0]);
        // Dark colours stay under the ink limit.
        let dark = separate([0.05, 0.02, 0.3]);
        assert!(dark.iter().sum::<f32>() <= INK_LIMIT + 1e-4, "{dark:?}");
    }

    #[test]
    fn press_proof_dulls_screen_colours_and_keeps_white() {
        let proof = Proof {
            simulate: Simulation::Press,
            paper: None,
        };
        let p = proof.prepare().unwrap().unwrap();
        // Opaque white, then the screen's purest blue.
        let mut px = vec![255, 255, 255, 255, 0, 0, 255, 255];
        p.apply(&mut px);
        assert!(px[..3].iter().all(|&v| v >= 250), "{px:?}");
        // Press blue (cyan and magenta) is not the screen's pure blue.
        assert!(px[4] > 20 || px[5] > 20, "{px:?}");
        assert_eq!(px[7], 255);
    }

    #[test]
    fn paper_colour_tints_blank_paper() {
        let proof = Proof {
            simulate: Simulation::Off,
            paper: Some([240, 235, 220]),
        };
        let p = proof.prepare().unwrap().unwrap();
        // Nothing drawn: transparent.
        let mut px = vec![0, 0, 0, 0];
        p.apply(&mut px);
        assert_eq!(px, vec![240, 235, 220, 255]);
    }

    #[test]
    fn refuses_profiles_that_are_not_cmyk() {
        let proof = Proof {
            simulate: Simulation::Profile {
                name: "junk.icc".into(),
                data: Arc::new(vec![0; 10]),
            },
            paper: None,
        };
        assert!(proof.prepare().is_err());
        assert!(!Proof::default().active());
    }
}

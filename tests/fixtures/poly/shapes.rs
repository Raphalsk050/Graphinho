//! Shape math used by the renderer.
use std::collections::HashMap;
use crate::util::{clamp, Point as P};
mod util;

/// Anything with an area.
pub trait Shape: Send {
    fn area(&self) -> f64;
}

/// A circle.
#[derive(Debug)]
pub struct Circle {
    pub radius: f64,
}

pub enum Kind { Round, Square(u8) }

pub const MAX: usize = 10;

impl Circle {
    pub fn new(radius: f64) -> Self {
        Circle { radius: clamp(radius) }
    }
}

impl Shape for Circle {
    fn area(&self) -> f64 {
        let k = Kind::Round;
        self.radius * self.scale()
    }
}

pub fn total(shapes: &[Box<dyn Shape>]) -> f64 {
    let m: HashMap<String, P> = HashMap::new();
    println!("{}", shapes.len());
    shapes.iter().map(|s| s.area()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn area_works() {
        assert_eq!(Circle::new(1.0).area(), total(&[]));
    }
}

use rand::{SeedableRng, seq::SliceRandom};
use rand_xoshiro::Xoshiro128PlusPlus;

#[derive(Clone)]
pub struct BagRandomizer<T> {
    bag: Vec<T>,
    idx: usize,
    rng: Xoshiro128PlusPlus,
}

impl<T> BagRandomizer<T> {
    pub fn from_parts(items: impl Iterator<Item = T>, seed: [u8; 16]) -> Self {
        let mut rng = Xoshiro128PlusPlus::from_seed(seed);
        let mut bag: Vec<T> = items.collect();
        bag.shuffle(&mut rng);
        Self { bag, idx: 0, rng }
    }

    pub fn cur(&self) -> &T {
        &self.bag[self.idx]
    }

    pub(super) fn peek_next(&self) -> T
    where
        T: Clone,
    {
        if let Some(piece) = self.bag.get(self.idx + 1) {
            return piece.clone();
        }
        let mut bag = self.bag.clone();
        bag.shuffle(&mut self.rng.clone());
        bag[0].clone()
    }

    pub fn next(&mut self) {
        self.idx += 1;
        if self.idx == self.bag.len() {
            self.bag.shuffle(&mut self.rng);
            self.idx = 0;
        }
    }
}

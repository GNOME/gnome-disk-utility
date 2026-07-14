use glib::Object;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

const MAX_SAMPLES: usize = 50;

#[derive(Debug)]
pub struct Sample {
    pub time: std::time::Instant,
    pub bytes: u64,
}

mod imp {
    use std::cell::{Cell, RefCell};

    use gtk::glib::ffi::G_USEC_PER_SEC;
    use itertools::Itertools;

    use super::*;

    #[derive(Debug, glib::Properties)]
    #[properties(wrapper_type = super::Estimator)]
    pub struct GduEstimator {
        #[property(get, construct_only)]
        target_bytes: Cell<u64>,
        #[property(get)]
        completed_bytes: Cell<u64>,
        #[property(get)]
        bytes_per_sec: Cell<u64>,
        #[property(get)]
        usec_remaining: Cell<u64>,
        samples: RefCell<Vec<Sample>>,
    }

    impl Default for GduEstimator {
        fn default() -> Self {
            Self {
                target_bytes: Default::default(),
                completed_bytes: Default::default(),
                bytes_per_sec: Default::default(),
                usec_remaining: Default::default(),
                samples: RefCell::new(Vec::with_capacity(MAX_SAMPLES)),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GduEstimator {
        const NAME: &'static str = "GduEstimator";
        type Type = super::Estimator;
    }

    #[glib::derived_properties]
    impl ObjectImpl for GduEstimator {}

    impl GduEstimator {
        pub fn add_sample(&self, completed_bytes: u64) {
            self.add_sample_at(completed_bytes, std::time::Instant::now());
        }

        pub(super) fn add_sample_at(&self, completed_bytes: u64, time: std::time::Instant) {
            if completed_bytes < self.completed_bytes.get() {
                return;
            }
            self.completed_bytes.set(completed_bytes);

            {
                let mut samples = self.samples.borrow_mut();
                if samples.len() == MAX_SAMPLES {
                    samples.remove(0);
                }
                samples.push(Sample {
                    time,
                    bytes: completed_bytes,
                });
            }

            self.update();
            self.update();
        }

        fn update(&self) {
            let (num_speeds, sum_of_speeds) = self.samples.borrow().iter().tuple_windows().fold(
                (0, 0.0),
                |(num_speeds, sum_of_speeds), (a, b)| {
                    let speed = (b.bytes - a.bytes) as f64 / ((b.time - a.time).as_secs_f64());
                    (num_speeds + 1, sum_of_speeds + speed)
                },
            );

            self.bytes_per_sec.set(0);
            self.usec_remaining.set(0);
            if num_speeds > 0 {
                let speed = (sum_of_speeds / num_speeds as f64) as u64;
                self.bytes_per_sec.set(speed);
                if speed > 0 {
                    let remaining_bytes = self.target_bytes.get() - self.completed_bytes.get();
                    self.usec_remaining
                        .set(G_USEC_PER_SEC as u64 * remaining_bytes / self.bytes_per_sec.get());
                }
            }

            {
                // freezes notifications until the guard is dropped at the end of the scope
                let _notify_guard = self.obj().freeze_notify();
                self.obj().notify("bytes-per-sec");
                self.obj().notify("usec-remaining");
            }
        }
    }
}

glib::wrapper! {
    pub struct Estimator(ObjectSubclass<imp::GduEstimator>);
}
impl Estimator {
    pub fn new(target_bytes: u64) -> Self {
        Object::builder()
            .property("target-bytes", target_bytes)
            .build()
    }
}
impl Estimator {
    pub fn add_sample(&self, completed_bytes: u64) {
        self.imp().add_sample(completed_bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add_sample(estimator: &Estimator, bytes: u64, time: std::time::Instant) {
        estimator.imp().add_sample_at(bytes, time);
    }

    #[test]
    fn estimates_remaining_time_from_microsecond_samples() {
        let estimator = Estimator::new(300);
        let base_time = std::time::Instant::now();

        add_sample(&estimator, 0, base_time);
        add_sample(
            &estimator,
            100,
            base_time + std::time::Duration::from_secs(1),
        );

        assert_eq!(estimator.completed_bytes(), 100);
        assert_eq!(estimator.bytes_per_sec(), 100);
        assert_eq!(
            estimator.usec_remaining(),
            2 * glib::ffi::G_USEC_PER_SEC as u64
        );
    }

    #[test]
    fn ignores_samples_with_decreasing_completed_bytes() {
        let estimator = Estimator::new(300);
        let base_time = std::time::Instant::now();

        add_sample(&estimator, 0, base_time);
        add_sample(
            &estimator,
            100,
            base_time + std::time::Duration::from_secs(1),
        );
        add_sample(
            &estimator,
            50,
            base_time + std::time::Duration::from_secs(2),
        );

        assert_eq!(estimator.completed_bytes(), 100);
        assert_eq!(estimator.bytes_per_sec(), 100);
        assert_eq!(
            estimator.usec_remaining(),
            2 * glib::ffi::G_USEC_PER_SEC as u64
        );
    }

    #[test]
    fn averages_speed_across_sample_pairs() {
        let estimator = Estimator::new(600);
        let base_time = std::time::Instant::now();

        add_sample(&estimator, 0, base_time);
        add_sample(
            &estimator,
            100,
            base_time + std::time::Duration::from_secs(1),
        );
        add_sample(
            &estimator,
            300,
            base_time + std::time::Duration::from_secs(2),
        );

        assert_eq!(estimator.completed_bytes(), 300);
        assert_eq!(estimator.bytes_per_sec(), 150);
        assert_eq!(
            estimator.usec_remaining(),
            2 * glib::ffi::G_USEC_PER_SEC as u64
        );
    }

    #[test]
    fn keeps_only_max_samples_when_estimating_speed() {
        let estimator = Estimator::new(5001);
        let base_time = std::time::Instant::now();

        add_sample(&estimator, 0, base_time);
        for i in 1..=MAX_SAMPLES {
            let bytes = 1 + (i as u64 - 1) * 100;
            add_sample(
                &estimator,
                bytes,
                base_time + std::time::Duration::from_secs(i as u64),
            );
        }

        assert_eq!(estimator.completed_bytes(), 4901);
        assert_eq!(estimator.bytes_per_sec(), 100);
        assert_eq!(estimator.usec_remaining(), glib::ffi::G_USEC_PER_SEC as u64);
    }
}

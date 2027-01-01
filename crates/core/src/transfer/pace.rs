//! How many requests a transfer keeps in flight, from how long their answers take.
//!
//! While nothing queues on the way, answers take as long with more requests in flight, so each
//! one added makes the transfer faster. Once they queue, answers take longer and the speed stays
//! the same: the added requests only delay everything else on the connection.

use std::time::Duration;

/// Requests in flight once the first is answered. That one goes alone: with three jobs sending
/// four at once on a link of 30 KB/s, the last answers took the 30 s a request has.
pub const START: usize = 4;
/// How long requests may queue, or an eighth of the time an answer takes when that is more.
const ROOM: Duration = Duration::from_millis(10);
/// A queue this long is acted upon at once, and the window does not grow while answers take as
/// long.
const LONG: Duration = Duration::from_secs(1);
/// Rounds in a row that must meet a queue: one or two can be TCP catching up with a larger window,
/// a lost packet, or a busy machine.
const PATIENCE: u32 = 3;
/// Rounds between two looks at how long answers take without a queue, which the route changes
/// over time.
const REFRESH: u32 = 100;

#[derive(Debug)]
pub struct Pace {
    window: usize,
    max: usize,
    /// Changes with the window. A round ends after as many answers as the window has requests.
    round: u32,
    answers: usize,
    /// Shortest answer in the second half of the round, when the window is full.
    low: Duration,
    /// Shortest answer: no queue, or nearly.
    base: Duration,
    /// No queue met yet: the window doubles.
    rising: bool,
    /// How many rounds in a row met a queue.
    queued: u32,
    /// The window to go to once `base` is measured, with one request in flight.
    resume: Option<usize>,
}

impl Pace {
    pub fn new(max: usize) -> Self {
        Self {
            window: 1,
            max,
            round: 0,
            answers: 0,
            low: Duration::MAX,
            base: Duration::MAX,
            rising: true,
            queued: 0,
            resume: Some(START.min(max)),
        }
    }

    /// Requests to keep in flight now.
    pub fn window(&self) -> usize {
        self.window
    }

    /// To give back to `answered` with the answer to a request sent now.
    pub fn round(&self) -> u32 {
        self.round
    }

    /// Takes the answer time of a full-size request.
    pub fn answered(&mut self, round: u32, took: Duration) {
        // Sent before the window changed: it says nothing about the new one.
        if round != self.round {
            return;
        }
        self.base = self.base.min(took);
        self.answers += 1;
        if self.answers * 2 > self.window {
            self.low = self.low.min(took);
        }
        if self.answers >= self.window {
            self.window = self.next();
            self.round = self.round.wrapping_add(1);
            self.answers = 0;
            self.low = Duration::MAX;
        }
    }

    fn next(&mut self) -> usize {
        if let Some(window) = self.resume.take() {
            return if self.low > LONG { 1 } else { window };
        }
        if self.round % REFRESH == REFRESH - 1 {
            self.rising = true;
            return self.measure(self.window);
        }
        let queued = self.low - self.base;
        let room = ROOM.max(self.base / 8);
        if queued > room {
            self.queued += 1;
            if self.queued < PATIENCE && queued < LONG {
                return self.window;
            }
            self.queued = 0;
            let fit = (self.base + room / 2).as_secs_f64() / self.low.as_secs_f64();
            let window = ((self.window as f64 * fit).round() as usize).max(1);
            // The shortest answer so far may date from the start of the connection, when TCP is
            // slow, and be too long.
            return if std::mem::take(&mut self.rising) {
                self.measure(window)
            } else {
                window
            };
        }
        self.queued = 0;
        if queued >= room / 2 || self.low > LONG {
            return self.window;
        }
        let more = if self.rising {
            self.window
        } else {
            (self.window / 4).max(1)
        };
        (self.window + more).min(self.max)
    }

    /// Empties the link to learn how long an answer takes without a queue.
    fn measure(&mut self, then: usize) -> usize {
        self.resume = Some(then);
        self.base = Duration::MAX;
        1
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    const MAX: usize = 32;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A link that carries one 64 KiB answer after the other.
    struct Link {
        latency: Duration,
        per_answer: Duration,
        now: Duration,
        free: Duration,
        /// Send time and round.
        inflight: VecDeque<(Duration, u32)>,
    }

    struct Run {
        answers: u32,
        time: Duration,
        longest: Duration,
        largest: usize,
    }

    impl Run {
        /// Share of what the link can carry.
        fn share(&self, link: &Link) -> f64 {
            (link.per_answer * self.answers).as_secs_f64() / self.time.as_secs_f64()
        }
    }

    impl Link {
        fn new(latency: Duration, per_answer: Duration) -> Self {
            Self {
                latency,
                per_answer,
                now: Duration::ZERO,
                free: Duration::ZERO,
                inflight: VecDeque::new(),
            }
        }

        fn carry(&mut self, pace: &mut Pace, answers: u32) -> Run {
            let start = self.now;
            let (mut longest, mut largest) = (Duration::ZERO, 0);
            for _ in 0..answers {
                while self.inflight.len() < pace.window() {
                    self.inflight.push_back((self.now, pace.round()));
                }
                largest = largest.max(self.inflight.len());
                let (sent, round) = self.inflight.pop_front().unwrap();
                self.free = self.free.max(sent + self.latency) + self.per_answer;
                self.now = self.free;
                longest = longest.max(self.now - sent);
                pace.answered(round, self.now - sent);
            }
            Run {
                answers,
                time: self.now - start,
                longest,
                largest,
            }
        }
    }

    #[test]
    fn grows_to_the_maximum_on_a_fast_link_with_latency() {
        for latency in [20, 50, 100] {
            let mut link = Link::new(ms(latency), Duration::from_micros(200));
            let mut pace = Pace::new(MAX);
            link.carry(&mut pace, 200);
            assert_eq!(pace.window(), MAX, "{latency} ms");
        }
    }

    #[test]
    fn a_maximum_under_the_start_is_kept() {
        let mut link = Link::new(ms(50), ms(1));
        let mut pace = Pace::new(2);
        assert_eq!(link.carry(&mut pace, 500).largest, 2);
    }

    #[test]
    fn fills_a_link_without_a_long_queue() {
        // 64 KiB take 5 ms at 100 Mbit/s and 52 ms at 10 Mbit/s.
        for (latency, per_answer) in [(20, 5), (100, 5), (50, 52), (200, 52)] {
            let mut link = Link::new(ms(latency), ms(per_answer));
            let mut pace = Pace::new(MAX);
            link.carry(&mut pace, 300);
            let run = link.carry(&mut pace, 1000);
            let share = run.share(&link);
            assert!(share > 0.9, "{latency} ms, {per_answer} ms: {share}");
            let queued = run.longest - ms(latency + per_answer);
            assert!(
                queued <= ms(latency + 2 * per_answer),
                "{latency} ms, {per_answer} ms: {queued:?}"
            );
        }
    }

    #[test]
    fn a_very_slow_link_gets_one_request_at_a_time() {
        let mut link = Link::new(ms(50), ms(2000));
        let mut pace = Pace::new(MAX);
        let run = link.carry(&mut pace, 1000);
        assert_eq!(run.largest, 1);
        assert!(run.share(&link) > 0.9);
    }

    #[test]
    fn a_link_that_turns_slow_is_left_to_the_answers_under_way() {
        let mut link = Link::new(ms(50), ms(5));
        let mut pace = Pace::new(MAX);
        link.carry(&mut pace, 300);
        link.per_answer = ms(2000);
        link.carry(&mut pace, 2 * MAX as u32);
        assert_eq!(link.carry(&mut pace, 1000).largest, 1);
    }

    #[test]
    fn a_server_that_takes_its_time_for_each_request_gets_no_more_of_them() {
        let mut link = Link::new(Duration::ZERO, ms(40));
        let mut pace = Pace::new(MAX);
        assert_eq!(link.carry(&mut pace, 1000).largest, START);
    }

    #[test]
    fn finds_its_way_back_when_the_link_changes() {
        let mut link = Link::new(ms(10), Duration::from_micros(200));
        let mut pace = Pace::new(MAX);
        link.carry(&mut pace, 500);
        link.latency = ms(150);
        link.carry(&mut pace, 1000);
        assert!(link.carry(&mut pace, 2000).time < ms(2000 * 150 / 16));
        link.per_answer = ms(50);
        link.carry(&mut pace, 500);
        assert!(link.carry(&mut pace, 500).largest <= 8);
    }

    #[test]
    fn answers_to_requests_sent_under_another_window_do_not_count() {
        let mut pace = Pace::new(MAX);
        let first = pace.round();
        pace.answered(first, ms(50));
        assert_eq!(pace.window(), START);
        for _ in 0..100 {
            pace.answered(first, ms(5000));
        }
        assert_eq!(pace.window(), START);
    }
}

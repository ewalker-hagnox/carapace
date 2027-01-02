//! How many requests a transfer keeps in flight, from how long their answers take.
//!
//! While nothing queues on the way, answers take as long with more requests in flight, so each
//! one added makes the transfer faster. Once they queue, answers take longer and the speed stays
//! the same: the added requests only delay everything else on the connection.
//!
//! Answer times also vary by themselves. A round has a queue when even its shortest answer takes
//! longer than the usual one does with a single request in flight.

use std::time::Duration;

/// Requests in flight once the first is answered. That one goes alone: with three jobs sending
/// four at once on a link of 30 KB/s, the last answers took 30 s.
pub const START: usize = 4;
/// How long requests may queue, or an eighth of the time an answer takes when that is more.
const ROOM: Duration = Duration::from_millis(10);
/// A queue this long is acted upon at once. Past `START`, the window does not grow while answers
/// take as long.
const LONG: Duration = Duration::from_secs(1);
/// Answers that decide a round, at least: the shortest of fewer is often a long one.
const SAMPLES: u32 = 4;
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
    /// Changes with the window.
    round: u32,
    /// The first round since the window last shrank.
    since: u32,
    /// The most requests in flight in this round.
    used: usize,
    /// Answers of this round, the first ones included.
    answers: usize,
    /// The ones that count, which come once the window has filled.
    counted: u32,
    low: Duration,
    sum: Duration,
    /// The last answer, and how many in a row took longer than the one before, over `LONG` more
    /// than usual.
    last: Duration,
    piling: u32,
    /// Mean answer without a queue, or nearly.
    base: Duration,
    /// No queue met yet: the window doubles.
    rising: bool,
    /// A second request only queued behind the first, for over `LONG`.
    slow: bool,
    /// How many rounds in a row met a queue.
    queued: u32,
    /// Rounds since `base` was measured.
    age: u32,
    /// The window to go to once `base` is measured, with one request in flight.
    resume: Option<usize>,
}

impl Pace {
    pub fn new(max: usize) -> Self {
        Self {
            window: 1,
            max,
            round: 0,
            since: 0,
            used: 0,
            answers: 0,
            counted: 0,
            low: Duration::MAX,
            sum: Duration::ZERO,
            last: Duration::ZERO,
            piling: 0,
            base: Duration::MAX,
            rising: true,
            slow: false,
            queued: 0,
            age: 0,
            resume: Some(START.min(max)),
        }
    }

    /// Requests to keep in flight now.
    pub fn window(&self) -> usize {
        self.window
    }

    /// Takes how many requests are in flight with the one sent now. Returns what to give back to
    /// `answered` with its answer.
    pub fn sent(&mut self, in_flight: usize) -> u32 {
        self.used = self.used.max(in_flight);
        self.round
    }

    /// Takes the answer time of a full-size request.
    pub fn answered(&mut self, round: u32, took: Duration) {
        if round >= self.since && self.piles_up(took) {
            self.low = took;
            self.end_round();
            return;
        }
        // Sent before the window changed: it says nothing about the new one.
        if round != self.round {
            return;
        }
        self.answers += 1;
        if self.answers > self.window / 2 {
            self.counted += 1;
            self.low = self.low.min(took);
            self.sum += took;
        }
        let enough = if round == 0 { 1 } else { SAMPLES };
        if self.answers >= self.window && self.counted >= enough {
            self.base = self.base.min(self.sum / self.counted);
            self.end_round();
        }
    }

    /// Whether the link turned slow. The round would take long to tell, with the queue kept full.
    /// After a mere pause, the answers it held come together, each shorter than the one before.
    fn piles_up(&mut self, took: Duration) -> bool {
        let late = took.saturating_sub(self.base) >= LONG;
        self.piling = if late && took > self.last {
            self.piling + 1
        } else {
            0
        };
        self.last = took;
        self.piling >= SAMPLES
    }

    fn end_round(&mut self) {
        let window = self.next();
        self.round += 1;
        if window < self.window {
            self.since = self.round;
        }
        self.window = window;
        self.used = 0;
        self.answers = 0;
        self.counted = 0;
        self.low = Duration::MAX;
        self.sum = Duration::ZERO;
        self.piling = 0;
    }

    fn next(&mut self) -> usize {
        if let Some(window) = self.resume.take() {
            return if self.low > LONG { 1 } else { window };
        }
        self.age += 1;
        if self.age == REFRESH {
            self.rising = true;
            self.slow = false;
            return self.measure(self.window);
        }
        let queued = self.low.saturating_sub(self.base);
        let room = ROOM.max(self.base / 8);
        if queued > room {
            self.queued += 1;
            let alone = self.window == 1;
            if self.queued < PATIENCE && (queued < LONG || alone) {
                return self.window;
            }
            self.queued = 0;
            // A single request does not queue behind others of its job, so the latency rose. Or
            // another job keeps a queue, and then this one takes its share of the link.
            if alone {
                self.rising = true;
                self.slow = false;
                return self.measure(1);
            }
            self.slow = queued >= LONG;
            let fit = (self.base + room / 2).as_secs_f64() / self.low.as_secs_f64();
            let used = self.window.min(self.used) as f64;
            let window = ((used * fit).round() as usize).max(1);
            // The usual answer so far may date from the start of the connection, when TCP is
            // slow, and be too long.
            return if std::mem::take(&mut self.rising) {
                self.measure(window)
            } else {
                window
            };
        }
        self.queued = 0;
        // A window that small files never fill says nothing about a larger one.
        if queued >= room / 2 || self.used < self.window {
            return self.window;
        }
        if self.low > LONG {
            let more = self.window < START && !self.slow;
            return (self.window + usize::from(more)).min(self.max);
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
        self.age = 0;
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

    /// What an answer takes more than the latency.
    #[derive(Debug, Clone, Copy)]
    enum Jitter {
        None,
        Even(f64),
        Normal(f64),
        Exponential(f64),
        /// One answer out of twenty.
        Spikes(f64),
    }

    /// A link that carries one 64 KiB answer after the other.
    struct Link {
        latency: Duration,
        jitter: Jitter,
        /// State of the generator.
        random: u64,
        per_answer: Duration,
        now: Duration,
        free: Duration,
        arrived: Duration,
        /// Send time, answer time and round.
        inflight: VecDeque<(Duration, Duration, u32)>,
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
                jitter: Jitter::None,
                random: 1,
                per_answer,
                now: Duration::ZERO,
                free: Duration::ZERO,
                arrived: Duration::ZERO,
                inflight: VecDeque::new(),
            }
        }

        /// Between 0 and 1, neither included.
        fn random(&mut self) -> f64 {
            self.random = self
                .random
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.random >> 33) as f64 + 0.5) / (1u64 << 31) as f64
        }

        fn late(&mut self) -> Duration {
            let ms = match self.jitter {
                Jitter::None => 0.0,
                Jitter::Even(max) => max * self.random(),
                Jitter::Normal(deviation) => {
                    let sum: f64 = (0..12).map(|_| self.random()).sum();
                    deviation * (sum - 6.0)
                }
                Jitter::Exponential(mean) => -mean * self.random().ln(),
                Jitter::Spikes(size) => {
                    if self.random() < 0.05 {
                        size
                    } else {
                        0.0
                    }
                }
            };
            Duration::from_secs_f64((self.latency.as_secs_f64() + ms / 1000.0).max(0.0))
        }

        fn send(&mut self, round: u32) {
            self.free = self.free.max(self.now) + self.per_answer;
            // TCP gives the answers in order.
            self.arrived = self.arrived.max(self.free + self.late());
            self.inflight.push_back((self.now, self.arrived, round));
        }

        fn receive(&mut self) -> (Duration, u32) {
            let (sent, arrived, round) = self.inflight.pop_front().unwrap();
            self.now = self.now.max(arrived);
            (arrived - sent, round)
        }

        fn carry(&mut self, pace: &mut Pace, answers: u32) -> Run {
            let start = self.now;
            let (mut longest, mut largest) = (Duration::ZERO, 0);
            for _ in 0..answers {
                while self.inflight.len() < pace.window() {
                    let round = pace.sent(self.inflight.len() + 1);
                    self.send(round);
                }
                largest = largest.max(self.inflight.len());
                let (took, round) = self.receive();
                longest = longest.max(took);
                pace.answered(round, took);
            }
            Run {
                answers,
                time: self.now - start,
                longest,
                largest,
            }
        }

        /// As 0.8 did, with the same number of requests in flight all along.
        fn carry_fixed(&mut self, window: usize, answers: u32) -> Duration {
            let start = self.now;
            for _ in 0..answers {
                while self.inflight.len() < window {
                    self.send(0);
                }
                self.receive();
            }
            self.now - start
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
    fn a_very_slow_link_gets_one_request_at_a_time_or_two() {
        let mut link = Link::new(ms(50), ms(2000));
        let mut pace = Pace::new(MAX);
        let run = link.carry(&mut pace, 1000);
        assert!(run.largest <= 2, "{}", run.largest);
        assert!(run.longest < ms(5000), "{:?}", run.longest);
        assert!(run.share(&link) > 0.9);
    }

    /// Each answer takes at most 1.6 s with four requests in flight. Where it takes longer, fewer
    /// requests are the point.
    #[test]
    fn is_not_slower_than_four_requests_on_any_link() {
        let jitters = [
            Jitter::None,
            Jitter::Even(30.0),
            Jitter::Normal(5.0),
            Jitter::Normal(20.0),
            Jitter::Exponential(10.0),
            Jitter::Exponential(50.0),
            Jitter::Exponential(200.0),
            Jitter::Spikes(300.0),
        ];
        for jitter in jitters {
            for latency in [1, 20, 50, 100, 300, 1300] {
                for per_answer in [200, 5_000, 52_000, 350_000] {
                    for answers in [400, 4000] {
                        let (mut fixed, mut paced) = (Duration::ZERO, Duration::ZERO);
                        for seed in 1..=5 {
                            let link = || Link {
                                jitter,
                                random: seed,
                                ..Link::new(ms(latency), Duration::from_micros(per_answer))
                            };
                            fixed += link().carry_fixed(START, answers);
                            paced += link().carry(&mut Pace::new(MAX), answers).time;
                        }
                        let speed = fixed.as_secs_f64() / paced.as_secs_f64();
                        assert!(
                            speed > 0.88,
                            "{jitter:?}, {latency} ms, {per_answer} us, {answers}: {speed}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn grows_on_a_link_whose_latency_varies() {
        for jitter in [Jitter::Normal(20.0), Jitter::Exponential(50.0)] {
            let link = || Link {
                jitter,
                ..Link::new(ms(50), Duration::from_micros(200))
            };
            let fixed = link().carry_fixed(START, 4000);
            let paced = link().carry(&mut Pace::new(MAX), 4000).time;
            assert!(paced * 2 < fixed, "{jitter:?}: {paced:?}, {fixed:?}");
        }
    }

    #[test]
    fn a_latency_over_a_second_gets_as_many_requests_as_at_the_start() {
        let mut link = Link::new(ms(1300), ms(1));
        let mut pace = Pace::new(MAX);
        link.carry(&mut pace, 40);
        assert_eq!(pace.window(), START);
        assert_eq!(link.carry(&mut pace, 500).largest, START);
    }

    #[test]
    fn a_pause_of_the_link_does_not_count_as_a_slow_link() {
        let mut link = Link::new(ms(50), Duration::from_micros(200));
        let mut pace = Pace::new(MAX);
        link.carry(&mut pace, 1000);
        assert_eq!(pace.window(), MAX);
        link.arrived = link.now + ms(3000);
        for (_, arrived, _) in &mut link.inflight {
            *arrived = link.arrived;
        }
        link.carry(&mut pace, MAX as u32);
        assert!(pace.window() >= MAX / 2, "{}", pace.window());
    }

    #[test]
    fn a_window_that_is_never_filled_does_not_grow() {
        let mut pace = Pace::new(MAX);
        for _ in 0..1000 {
            // A file of three requests.
            let sent = [1, 2, 3].map(|n| pace.sent(n));
            for round in sent {
                pace.answered(round, ms(50));
            }
        }
        assert_eq!(pace.window(), START);
    }

    #[test]
    fn a_link_that_turns_slow_is_left_to_the_answers_under_way() {
        let mut link = Link::new(ms(50), ms(5));
        let mut pace = Pace::new(MAX);
        link.carry(&mut pace, 300);
        link.per_answer = ms(2000);
        // The ones under way still come fast, then the slow ones, each later than the last.
        let soon = link.inflight.len() as u32 + SAMPLES + 2;
        link.carry(&mut pace, soon);
        assert!(pace.window() <= 2, "{}", pace.window());
        // The requests under way.
        link.carry(&mut pace, MAX as u32);
        assert!(link.carry(&mut pace, 1000).largest <= 2);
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
    fn a_latency_that_rises_is_not_taken_for_a_queue() {
        for (latency, per_answer) in [(20, 5), (20, 2), (10, 5)] {
            // At several points of the rounds between two measures of the usual answer.
            for before in (100..3000).step_by(100) {
                // Slower at first, so that the window has met a queue.
                let link = || Link::new(ms(latency), ms(3 * per_answer));
                let (mut link, mut fixed) = (link(), link());
                let mut pace = Pace::new(MAX);
                link.carry(&mut pace, 300);
                link.per_answer = ms(per_answer);
                fixed.per_answer = ms(per_answer);
                link.carry(&mut pace, before);
                link.latency = ms(150);
                fixed.latency = ms(150);
                let fixed = fixed.carry_fixed(START, 600);
                let paced = link.carry(&mut pace, 600).time;
                assert!(
                    paced < fixed,
                    "{latency} ms, {per_answer} ms, {before}: {paced:?}, {fixed:?}"
                );
            }
        }
    }

    #[test]
    fn answers_to_requests_sent_under_another_window_do_not_count() {
        let mut pace = Pace::new(MAX);
        let first = pace.sent(1);
        pace.answered(first, ms(50));
        assert_eq!(pace.window(), START);
        for _ in 0..100 {
            pace.answered(first, ms(5000));
        }
        assert_eq!(pace.window(), START);
    }
}

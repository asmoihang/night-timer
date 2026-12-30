use chrono::{DateTime, Local, LocalResult, TimeZone, Timelike};

pub const MIN: i64 = 60_000;
pub const ADD: i64 = 10 * MIN;
pub const DURATION_CHOICES: [u32; 4] = [15, 30, 60, 120];
pub const CLOCK_CHOICES: [u32; 4] = [1380, 1410, 0, 30];

#[derive(Copy, Clone, Debug)]
pub struct Now {
    pub wall: i64,
    pub ticks: i64,
}
impl Now {
    pub fn local(self) -> DateTime<Local> {
        local(self.wall)
    }
}

pub fn local(ms: i64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .expect("valid system time")
}

fn next_time<T: TimeZone>(now: DateTime<T>, minutes: u32) -> Option<i64> {
    let zone = now.timezone();
    let date = now.date_naive();
    let time = date.and_hms_opt(minutes / 60, minutes % 60, 0)?;
    for (i, candidate) in [time, time.checked_add_days(chrono::Days::new(1))?]
        .into_iter()
        .enumerate()
    {
        // An ambiguous local hour can occur twice. Choose its next real occurrence.
        match zone.from_local_datetime(&candidate) {
            LocalResult::Single(t) if t > now => return Some(t.timestamp_millis()),
            LocalResult::Ambiguous(a, b) => {
                if a > now {
                    return Some(a.timestamp_millis());
                }
                if b > now {
                    return Some(b.timestamp_millis());
                }
            }
            LocalResult::None if i == 1 || candidate > now.naive_local() => return None,
            _ => (),
        }
    }
    None
}

pub fn date_parts(now: Now, target: i64) -> (String, String) {
    let end = local(target);
    let day = match (end.date_naive() - now.local().date_naive()).num_days() {
        0 => "今天".to_owned(),
        1 => "明天".to_owned(),
        2 => "后天".to_owned(),
        _ => end.format("%m月%d日").to_string(),
    };
    (day, end.format("%H:%M").to_string())
}

pub struct Form {
    pub fixed: bool,
    pub remind: bool,
    pub force_when_locked: bool,
    values: [u32; 2],
}

impl Form {
    pub fn new(now: Now) -> Self {
        Self {
            fixed: false,
            remind: true,
            force_when_locked: false,
            values: [60, ((now.local().hour() + 1) % 24) * 60],
        }
    }
    pub fn value(&self) -> u32 {
        self.values[self.fixed as usize]
    }
    pub fn choices(&self) -> [u32; 4] {
        if self.fixed {
            CLOCK_CHOICES
        } else {
            DURATION_CHOICES
        }
    }
    pub fn preset(&mut self, i: usize) {
        self.values[self.fixed as usize] = self.choices()[i];
    }
    pub fn max(&self, hour: bool) -> u32 {
        if !hour {
            59
        } else if self.fixed {
            23
        } else {
            99
        }
    }
    pub fn part(&self, hour: bool) -> u32 {
        if hour {
            self.value() / 60
        } else {
            self.value() % 60
        }
    }
    pub fn put(&mut self, hour: bool, value: u32) {
        if value <= self.max(hour) {
            let v = &mut self.values[self.fixed as usize];
            *v = if hour {
                value * 60 + *v % 60
            } else {
                *v / 60 * 60 + value
            };
        }
    }
    pub fn step(&mut self, hour: bool, by: i32) {
        self.put(
            hour,
            (self.part(hour) as i32 + by).rem_euclid(self.max(hour) as i32 + 1) as u32,
        )
    }
    pub fn plan(&self, n: Now) -> Result<Plan, &'static str> {
        let ms = if self.fixed {
            next_time(n.local(), self.value()).ok_or("此时刻不存在，请重新选择")? - n.wall
        } else {
            self.value() as i64 * MIN
        };
        if ms <= 0 {
            return Err("请设置至少 1 分钟");
        }
        Ok(Plan {
            fixed: self.fixed,
            remind: self.remind,
            force_when_locked: self.force_when_locked,
            span: ms,
            until: if self.fixed {
                n.wall + ms
            } else {
                n.ticks + ms
            },
            last_poll: n.ticks,
            alert: false,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Alert,
    Expired,
    Missed,
}

pub struct Plan {
    pub remind: bool,
    pub alert: bool,
    pub force_when_locked: bool,
    fixed: bool,
    pub span: i64,
    until: i64,
    last_poll: i64,
}

impl Plan {
    // Relative plans follow elapsed boot time, including sleep. Fixed plans use an absolute wall time.
    pub fn left(&self, n: Now) -> i64 {
        self.until - if self.fixed { n.wall } else { n.ticks }
    }
    pub fn seconds(&self, n: Now) -> i64 {
        (self.left(n).max(0) + 999) / 1000
    }
    pub fn target(&self, n: Now) -> i64 {
        n.wall + self.left(n)
    }
    pub fn extend(&mut self, n: Now) -> bool {
        if self.left(n) <= 0 || self.left(n) + ADD >= 100 * 60 * MIN {
            return false;
        }
        self.until += ADD;
        self.span += ADD;
        self.alert = false;
        true
    }
    pub fn poll(&mut self, n: Now) -> Event {
        let gap = n.ticks - self.last_poll;
        self.last_poll = n.ticks;
        let left = self.left(n);
        if left <= 0 {
            // Never issue a surprise shutdown after resuming, jumping over the deadline, or blocking the message loop.
            if gap > 5000 || left < -3000 || (self.remind && !self.alert) {
                Event::Missed
            } else {
                Event::Expired
            }
        } else if self.remind && !self.alert && left <= MIN {
            self.alert = true;
            Event::Alert
        } else {
            Event::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    fn base() -> Now {
        Now {
            wall: 1_700_000_000_000,
            ticks: 98765,
        }
    }
    fn at(offset: i64) -> Now {
        Now {
            wall: base().wall + offset,
            ticks: base().ticks + offset,
        }
    }
    #[test]
    fn fixed_midnight_and_equal_minute() {
        let n = Utc.with_ymd_and_hms(2026, 12, 31, 23, 59, 50).unwrap();
        assert_eq!(next_time(n, 15).unwrap() - n.timestamp_millis(), 910_000);
        assert_eq!(
            next_time(n, 1439).unwrap() - n.timestamp_millis(),
            86_350_000
        );
        assert_eq!(next_time(n, 1440), None);
    }
    #[test]
    fn reject_zero_duration_and_keep_modes_independent() {
        let mut f = Form::new(base());
        f.put(true, 0);
        assert!(f.plan(base()).is_err());
        f.fixed = true;
        f.preset(2);
        assert!(f.plan(base()).is_ok());
        f.step(true, -1);
        f.step(false, -1);
        assert_eq!(f.value(), 1439);
        f.fixed = false;
        assert_eq!(f.value(), 0);
    }
    #[test]
    fn relative_ignores_wall_clock_jump() {
        let p = Form::new(base()).plan(base()).unwrap();
        assert_eq!(
            p.seconds(Now {
                wall: base().wall + 86400000,
                ..at(5000)
            }),
            3595
        );
        assert_eq!(p.seconds(at(1)), 3600);
    }
    #[test]
    fn fixed_ignores_tick_jump() {
        let mut f = Form::new(base());
        f.fixed = true;
        let p = f.plan(base()).unwrap();
        assert_eq!(p.left(base()), p.left(Now { ticks: 0, ..base() }));
    }
    #[test]
    fn warning_once_per_deadline_and_postpone() {
        let mut p = Form::new(base()).plan(base()).unwrap();
        assert_eq!(p.poll(at(59 * MIN - 1)), Event::None);
        assert_eq!(p.poll(at(59 * MIN)), Event::Alert);
        assert_eq!(p.poll(at(59 * MIN + 100)), Event::None);
        assert!(p.extend(at(59 * MIN + 100)));
        assert!(!p.alert);
        assert_eq!(p.poll(at(60 * MIN)), Event::None);
        assert_eq!(p.poll(at(69 * MIN)), Event::Alert);
        assert_eq!(p.poll(at(70 * MIN - 10)), Event::None);
        assert_eq!(p.poll(at(70 * MIN)), Event::Expired);
    }
    #[test]
    fn missed_deadlines_are_never_executed() {
        let mut p = Form::new(base()).plan(base()).unwrap();
        assert_eq!(p.poll(at(70 * MIN)), Event::Missed);
        let mut f = Form::new(base());
        f.remind = false;
        assert_eq!(f.plan(base()).unwrap().poll(at(60 * MIN)), Event::Missed);
    }
    #[test]
    fn reminder_optional() {
        let mut f = Form::new(base());
        f.remind = false;
        let mut p = f.plan(base()).unwrap();
        assert_eq!(p.poll(at(60 * MIN - 70)), Event::None);
        assert_eq!(p.poll(at(60 * MIN + 100)), Event::Expired);
    }
    #[test]
    fn one_minute_immediate_alert() {
        let mut f = Form::new(base());
        f.put(true, 0);
        f.put(false, 1);
        let mut p = f.plan(base()).unwrap();
        assert_eq!(p.poll(base()), Event::Alert);
        assert_eq!(p.seconds(at(MIN - 1)), 1);
    }
}

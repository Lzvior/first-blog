use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayMode {
    List,
    One,
    Random,
}

impl Default for PlayMode {
    fn default() -> Self {
        Self::List
    }
}

/// 播放队列的纯状态机：不碰 DOM、不碰 Audio。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueState {
    pub len: usize,
    pub index: usize,
    pub mode: PlayMode,
}

impl QueueState {
    pub fn new(len: usize, mode: PlayMode) -> Self {
        Self { len, index: 0, mode }
    }

    pub fn cycle_mode(&mut self) -> PlayMode {
        self.mode = match self.mode {
            PlayMode::List => PlayMode::One,
            PlayMode::One => PlayMode::Random,
            PlayMode::Random => PlayMode::List,
        };
        self.mode
    }

    /// `auto` 表示歌曲自然播完；单曲循环只对自动结束生效。
    /// `rand` 返回 [0,1) 随机数，便于测试时注入。
    pub fn next(&mut self, auto: bool, rand: f32) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        if self.mode == PlayMode::One && auto {
            return Some(self.index);
        }
        let next = match self.mode {
            PlayMode::Random => {
                if self.len == 1 {
                    0
                } else {
                    let mut candidate = (rand.clamp(0.0, 0.999_999) * self.len as f32) as usize;
                    if candidate == self.index {
                        candidate = (candidate + 1) % self.len;
                    }
                    candidate
                }
            }
            _ => (self.index + 1) % self.len,
        };
        self.index = next;
        Some(next)
    }

    pub fn prev(&mut self) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        self.index = (self.index + self.len - 1) % self.len;
        Some(self.index)
    }

    pub fn select(&mut self, index: usize) -> Option<usize> {
        if index >= self.len {
            return None;
        }
        self.index = index;
        Some(index)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EqPreset {
    pub id: &'static str,
    /// 低架滤波器：中心频率 Hz 与增益 dB
    pub low_hz: f32,
    pub low_gain: f32,
    /// 峰值滤波器：中心频率 Hz、Q 与增益 dB
    pub mid_hz: f32,
    pub mid_q: f32,
    pub mid_gain: f32,
    /// 高架滤波器：中心频率 Hz 与增益 dB
    pub high_hz: f32,
    pub high_gain: f32,
}

pub const EQ_PRESETS: [EqPreset; 3] = [
    EqPreset {
        id: "crystal",
        low_hz: 220.0,
        low_gain: 1.5,
        mid_hz: 1200.0,
        mid_q: 0.9,
        mid_gain: -0.5,
        high_hz: 5200.0,
        high_gain: 2.0,
    },
    EqPreset {
        id: "hall",
        low_hz: 180.0,
        low_gain: 3.0,
        mid_hz: 1000.0,
        mid_q: 0.8,
        mid_gain: -1.0,
        high_hz: 4200.0,
        high_gain: 1.0,
    },
    EqPreset {
        id: "lofi",
        low_hz: 260.0,
        low_gain: 2.0,
        mid_hz: 900.0,
        mid_q: 0.7,
        mid_gain: 0.5,
        high_hz: 3400.0,
        high_gain: -5.0,
    },
];

pub fn eq_preset(id: &str) -> Option<&'static EqPreset> {
    EQ_PRESETS.iter().find(|preset| preset.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_advances_and_wraps() {
        let mut queue = QueueState::new(3, PlayMode::List);
        assert_eq!(queue.next(false, 0.0), Some(1));
        assert_eq!(queue.next(false, 0.0), Some(2));
        assert_eq!(queue.next(false, 0.0), Some(0));
        assert_eq!(queue.prev(), Some(2));
    }

    #[test]
    fn one_repeats_only_when_auto() {
        let mut queue = QueueState::new(3, PlayMode::One);
        assert_eq!(queue.next(true, 0.0), Some(0));
        assert_eq!(queue.next(false, 0.0), Some(1));
    }

    #[test]
    fn random_never_picks_current_when_possible() {
        let mut queue = QueueState::new(3, PlayMode::Random);
        queue.index = 1;
        // rand=0.5 -> candidate 1，与当前相同则顺延到 2
        assert_eq!(queue.next(false, 0.5), Some(2));
        assert_eq!(queue.next(false, 0.99), Some(0));
    }
}

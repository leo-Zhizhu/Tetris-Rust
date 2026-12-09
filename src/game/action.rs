#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    RotateClockwise,
    RotateCounterclockwise,
    Left,
    Right,
    SoftDrop,
    HardDrop,
    Wait,
}

pub fn parse_actions(bytes: &[u8]) -> Result<Vec<Action>, &'static str> {
    let mut actions = Vec::new();
    for &byte in bytes {
        let action = match byte {
            b'C' => Action::RotateClockwise,
            b'W' => Action::RotateCounterclockwise,
            b'L' => Action::Left,
            b'R' => Action::Right,
            b'D' => Action::SoftDrop,
            b'H' => Action::HardDrop,
            b'E' => Action::Wait,
            byte if byte.is_ascii_whitespace() => continue,
            _ => return Err("invalid input"),
        };
        actions.push(action);
    }
    Ok(actions)
}

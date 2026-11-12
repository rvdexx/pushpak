use crate::model::{Card, CardState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    ToDo,
    Running,
    NeedsYou,
    Review,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    Left,
    Right,
    Top,
    Bottom,
}

impl Column {
    pub const ALL: [Column; 5] = [
        Column::ToDo,
        Column::Running,
        Column::NeedsYou,
        Column::Review,
        Column::Done,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Column::ToDo => "TO DO",
            Column::Running => "RUNNING",
            Column::NeedsYou => "NEEDS YOU",
            Column::Review => "REVIEW",
            Column::Done => "DONE",
        }
    }

    pub fn of(state: CardState) -> Column {
        match state {
            CardState::Inbox | CardState::Queued | CardState::Stopped | CardState::Failed => {
                Column::ToDo
            }
            CardState::Running => Column::Running,
            CardState::NeedsYou => Column::NeedsYou,
            CardState::Review => Column::Review,
            CardState::Done => Column::Done,
        }
    }

    pub fn flags_moves(self) -> bool {
        matches!(self, Column::Running | Column::NeedsYou | Column::Review)
    }

    fn index(self) -> usize {
        Column::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }
}

pub type Columns = [Vec<usize>; 5];

#[cfg(test)]
pub fn columns(cards: &[Card]) -> Columns {
    let all: Vec<usize> = (0..cards.len()).collect();
    visible_columns(cards, &all)
}

pub fn visible_columns(cards: &[Card], visible: &[usize]) -> Columns {
    let mut grouped: Columns = Default::default();
    for index in visible {
        grouped[Column::of(cards[*index].state).index()].push(*index);
    }
    grouped
}

pub fn locate(columns: &Columns, card_index: usize) -> Option<(usize, usize)> {
    columns.iter().enumerate().find_map(|(column, members)| {
        members
            .iter()
            .position(|member| *member == card_index)
            .map(|row| (column, row))
    })
}

pub fn step(columns: &Columns, selected: usize, step: Step) -> Option<usize> {
    let Some((column, row)) = locate(columns, selected) else {
        return columns.iter().find_map(|members| members.first().copied());
    };
    let members = &columns[column];
    match step {
        Step::Up => members.get(row.saturating_sub(1)).copied(),
        Step::Down => members.get((row + 1).min(members.len() - 1)).copied(),
        Step::Top => members.first().copied(),
        Step::Bottom => members.last().copied(),
        Step::Left => (0..column)
            .rev()
            .find_map(|c| row_or_last(&columns[c], row))
            .or(Some(selected)),
        Step::Right => (column + 1..columns.len())
            .find_map(|c| row_or_last(&columns[c], row))
            .or(Some(selected)),
    }
}

fn row_or_last(members: &[usize], row: usize) -> Option<usize> {
    members.get(row).or_else(|| members.last()).copied()
}

pub fn scroll_start(row: usize, visible: usize, total: usize) -> usize {
    if visible == 0 || total <= visible {
        return 0;
    }
    row.saturating_sub(visible - 1).min(total - visible)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(state: CardState) -> Card {
        Card {
            state,
            ..Card::default()
        }
    }

    fn sample() -> Columns {
        columns(&[
            card(CardState::NeedsYou),
            card(CardState::Running),
            card(CardState::Running),
            card(CardState::Queued),
            card(CardState::Inbox),
            card(CardState::Failed),
            card(CardState::Done),
        ])
    }

    #[test]
    fn states_land_in_their_jira_style_columns() {
        let grouped = sample();
        assert_eq!(grouped[0], vec![3, 4, 5]);
        assert_eq!(grouped[1], vec![1, 2]);
        assert_eq!(grouped[2], vec![0]);
        assert!(grouped[3].is_empty());
        assert_eq!(grouped[4], vec![6]);
    }

    #[test]
    fn up_and_down_stay_inside_a_column() {
        let grouped = sample();
        assert_eq!(step(&grouped, 3, Step::Down), Some(4));
        assert_eq!(step(&grouped, 5, Step::Down), Some(5));
        assert_eq!(step(&grouped, 3, Step::Up), Some(3));
        assert_eq!(step(&grouped, 3, Step::Bottom), Some(5));
        assert_eq!(step(&grouped, 5, Step::Top), Some(3));
    }

    #[test]
    fn left_and_right_skip_empty_columns_and_keep_the_row_when_they_can() {
        let grouped = sample();
        assert_eq!(step(&grouped, 4, Step::Right), Some(2));
        assert_eq!(step(&grouped, 5, Step::Right), Some(2));
        assert_eq!(step(&grouped, 0, Step::Right), Some(6));
        assert_eq!(step(&grouped, 6, Step::Left), Some(0));
        assert_eq!(step(&grouped, 3, Step::Left), Some(3));
        assert_eq!(step(&grouped, 6, Step::Right), Some(6));
    }

    #[test]
    fn scrolling_keeps_the_selected_card_in_view() {
        assert_eq!(scroll_start(0, 3, 10), 0);
        assert_eq!(scroll_start(2, 3, 10), 0);
        assert_eq!(scroll_start(5, 3, 10), 3);
        assert_eq!(scroll_start(9, 3, 10), 7);
        assert_eq!(scroll_start(4, 5, 3), 0);
    }
}

//! Cutting one recorded stretch of time at the UTC boundaries it crosses.
//!
//! An hour and a day are buckets a report groups by, and a stretch of activity
//! owes each bucket the part of its own length that falls there: a session that
//! ran from 10:40 to 11:20 is twenty minutes in one hour and twenty in the
//! next, not forty in the one it started in. The split never changes the total:
//! rounding is carried forward from one piece to the next.

use super::window::MS_PER_DAY;

/// One UTC hour, in unix milliseconds.
pub(super) const MS_PER_HOUR: i64 = 3_600_000;

/// The share of one stretch that a single boundary bucket keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Piece {
    /// The bucket's own start, the instant it is grouped by.
    pub(super) start_ms: i64,
    /// The part of the stretched total that falls in it.
    pub(super) ms: i64,
}

/// Splits `total_ms` over the UTC days `[start_ms, end_ms)` touches.
pub(super) fn by_day(start_ms: i64, end_ms: i64, total_ms: i64) -> Vec<Piece> {
    split(start_ms, end_ms, total_ms, MS_PER_DAY)
}

/// Splits `total_ms` over the UTC hours `[start_ms, end_ms)` touches.
pub(super) fn by_hour(start_ms: i64, end_ms: i64, total_ms: i64) -> Vec<Piece> {
    split(start_ms, end_ms, total_ms, MS_PER_HOUR)
}

/// Walks the boundaries of `step_ms` between the two instants and hands each
/// piece its share of `total_ms`.
///
/// A stretch without length is a session the tracker never closed: it recorded
/// time against an instant, and that time stays with the instant instead of
/// disappearing from the report.
fn split(start_ms: i64, end_ms: i64, total_ms: i64, step_ms: i64) -> Vec<Piece> {
    // Most observations fit in one bucket. Avoid allocating the temporary
    // weights and shares for every short foreground change.
    if end_ms <= start_ms || start_ms.div_euclid(step_ms) == (end_ms - 1).div_euclid(step_ms) {
        return vec![Piece {
            start_ms,
            ms: total_ms,
        }];
    }
    let mut starts = Vec::new();
    let mut weights = Vec::new();
    let mut cursor = start_ms;
    while cursor < end_ms {
        let boundary = (cursor.div_euclid(step_ms) + 1)
            .saturating_mul(step_ms)
            .min(end_ms);
        starts.push(cursor);
        weights.push(boundary.saturating_sub(cursor));
        cursor = boundary;
    }
    starts
        .into_iter()
        .zip(allocate(&weights, total_ms))
        .map(|(start_ms, ms)| Piece { start_ms, ms })
        .collect()
}

/// Distributes `total_ms` over `weights` in proportion, keeping the sum exact.
///
/// Each piece takes its own share less what the pieces before it already took,
/// so a rounded-up piece can only take a millisecond from the one after it, and
/// the last piece closes the total.
fn allocate(weights: &[i64], total_ms: i64) -> Vec<i64> {
    let weight_sum = weights
        .iter()
        .map(|weight| i128::from(*weight))
        .sum::<i128>();
    if weight_sum <= 0 {
        return vec![0; weights.len()];
    }
    let total = i128::from(total_ms);
    let mut walked = 0i128;
    let mut taken = 0i128;
    let mut shares = Vec::with_capacity(weights.len());
    for weight in weights {
        walked += i128::from(*weight);
        let target = total * walked / weight_sum;
        shares.push(i64::try_from(target - taken).unwrap_or(0));
        taken = target;
    }
    shares
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(pieces: &[Piece]) -> i64 {
        pieces.iter().map(|piece| piece.ms).sum()
    }

    #[test]
    fn a_stretch_inside_one_bucket_stays_whole() {
        let start = 10 * MS_PER_HOUR + 1_234;
        let pieces = by_hour(start, start + 60_000, 60_000);
        assert_eq!(
            pieces,
            vec![Piece {
                start_ms: start,
                ms: 60_000
            }]
        );
    }

    #[test]
    fn a_stretch_across_a_boundary_owes_each_side_its_own_length() {
        let start = 10 * MS_PER_HOUR + 40 * 60_000;
        let pieces = by_hour(start, start + 40 * 60_000, 40 * 60_000);
        assert_eq!(
            pieces,
            vec![
                Piece {
                    start_ms: start,
                    ms: 20 * 60_000
                },
                Piece {
                    start_ms: 11 * MS_PER_HOUR,
                    ms: 20 * 60_000
                }
            ]
        );
    }

    #[test]
    fn rounding_is_carried_forward_so_the_sum_never_moves() {
        let pieces = by_hour(0, 4 * MS_PER_HOUR, 1);
        assert_eq!(total(&pieces), 1);
        assert_eq!(
            pieces.iter().map(|piece| piece.ms).collect::<Vec<_>>(),
            vec![0, 0, 0, 1]
        );

        let odd = by_hour(0, 3 * MS_PER_HOUR, 1_000);
        assert_eq!(total(&odd), 1_000);
        assert_eq!(
            odd.iter().map(|piece| piece.ms).collect::<Vec<_>>(),
            vec![333, 333, 334]
        );
    }

    #[test]
    fn days_split_at_midnight() {
        let day = 20_000 * MS_PER_DAY;
        let pieces = by_day(day - MS_PER_HOUR, day + MS_PER_HOUR, 7_200_000);
        assert_eq!(
            pieces,
            vec![
                Piece {
                    start_ms: day - MS_PER_HOUR,
                    ms: 3_600_000
                },
                Piece {
                    start_ms: day,
                    ms: 3_600_000
                }
            ]
        );
        assert_eq!(total(&pieces), 7_200_000);
    }

    #[test]
    fn an_instant_keeps_the_time_recorded_against_it() {
        let instant = 12_345;
        assert_eq!(
            by_day(instant, instant, 900_000),
            vec![Piece {
                start_ms: instant,
                ms: 900_000
            }]
        );
        assert_eq!(by_hour(instant, instant, 0)[0].ms, 0);
    }
}

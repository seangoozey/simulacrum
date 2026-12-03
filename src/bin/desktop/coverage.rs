use simulacrum::recovery::Range;

const BUCKETS: u64 = 128;

/// Byte counts are ordered as recovered, unreadable, and unconfirmed.
pub(super) struct Coverage {
    pub(super) total: u64,
    pub(super) counts: [u64; 3],
    pub(super) buckets: Vec<[u64; 3]>,
    pub(super) largest_unreadable: Option<Range>,
}

impl Coverage {
    /// Missing ranges are ordered and disjoint. Unreadable annotations are
    /// contained in those gaps, but archive annotations can overlap or be unordered.
    pub(super) fn new(total: u64, missing: &[Range], unreadable: &[Range]) -> Self {
        let mut merged: Vec<Range> = Vec::new();
        let mut unreadable = unreadable.to_vec();
        unreadable.sort_unstable_by_key(|range| range.offset);
        for range in unreadable {
            if let Some(previous) = merged.last_mut()
                && end(*previous) >= range.offset
            {
                previous.len = end(*previous).max(end(range)) - previous.offset;
            } else {
                merged.push(range);
            }
        }
        let largest_unreadable = merged.iter().copied().max_by_key(|range| range.len);
        let count = total.min(BUCKETS);
        let mut buckets = Vec::with_capacity(count as usize);
        let mut counts = [0; 3];
        for index in 0..count {
            let from = boundary(total, count, index);
            let to = boundary(total, count, index + 1);
            let gap_bytes = bytes_in(missing, from, to);
            let bad_bytes = bytes_in(&merged, from, to).min(gap_bytes);
            let bucket = [to - from - gap_bytes, bad_bytes, gap_bytes - bad_bytes];
            for (sum, value) in counts.iter_mut().zip(bucket) {
                *sum += value;
            }
            buckets.push(bucket);
        }
        Self {
            total,
            counts,
            buckets,
            largest_unreadable,
        }
    }
}

fn boundary(total: u64, count: u64, index: u64) -> u64 {
    ((u128::from(total) * u128::from(index)) / u128::from(count)) as u64
}

fn end(range: Range) -> u64 {
    range.offset + range.len
}

fn bytes_in(ranges: &[Range], from: u64, to: u64) -> u64 {
    let first = ranges.partition_point(|range| end(*range) <= from);
    ranges[first..]
        .iter()
        .take_while(|range| range.offset < to)
        .map(|range| end(*range).min(to) - range.offset.max(from))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_keeps_unconfirmed_bytes_and_merges_unreadable_annotations() {
        let missing = [
            Range {
                offset: 100,
                len: 400,
            },
            Range {
                offset: 800,
                len: 200,
            },
        ];
        let bad = [
            Range {
                offset: 220,
                len: 80,
            },
            Range {
                offset: 150,
                len: 100,
            },
            Range {
                offset: 300,
                len: 30,
            },
        ];
        let coverage = Coverage::new(1000, &missing, &bad);
        assert_eq!(coverage.counts, [400, 180, 420]);
        assert_eq!(
            coverage.largest_unreadable,
            Some(Range {
                offset: 150,
                len: 180
            })
        );
        assert_eq!(coverage.buckets.len(), BUCKETS as usize);
        assert!(
            coverage
                .buckets
                .iter()
                .any(|bucket| bucket.iter().filter(|&&bytes| bytes > 0).count() > 1)
        );
    }

    #[test]
    fn a_large_disk_keeps_exact_totals() {
        let coverage = Coverage::new(u64::MAX, &[], &[]);
        assert_eq!(coverage.counts, [u64::MAX, 0, 0]);
    }
}

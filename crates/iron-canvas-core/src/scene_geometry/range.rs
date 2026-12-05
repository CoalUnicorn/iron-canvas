//! Cell coordinates and inclusive ranges.

/// One grid coordinate. Both axes are 1-based; no sheet identity is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellCoord {
    pub row: i32,
    pub col: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridRange {
    pub first: CellCoord,
    pub last: CellCoord,
}
impl GridRange {
    /// Return the same inclusive range with its coordinates ordered.
    ///
    /// Pointer drags can end above or left of their anchor, so callers may
    /// provide either corner as `first` without changing the represented area.
    pub fn normalized(self) -> Self {
        Self {
            first: CellCoord {
                row: self.first.row.min(self.last.row),
                col: self.first.col.min(self.last.col),
            },
            last: CellCoord {
                row: self.first.row.max(self.last.row),
                col: self.first.col.max(self.last.col),
            },
        }
    }

    pub fn contains(self, cell: CellCoord) -> bool {
        let range = self.normalized();
        (range.first.row..=range.last.row).contains(&cell.row)
            && (range.first.col..=range.last.col).contains(&cell.col)
    }

    /// Whether the two inclusive ranges share a cell. Both inputs are
    /// normalized first.
    pub fn intersects(self, other: Self) -> bool {
        let a = self.normalized();
        let b = other.normalized();
        a.first.row <= b.last.row
            && b.first.row <= a.last.row
            && a.first.col <= b.last.col
            && b.first.col <= a.last.col
    }

    /// Split this range around `remove` into at most four disjoint ranges.
    ///
    /// The result covers every cell of `self` that `remove` does not cover.
    /// Both inputs are normalized first, so pointer drag corners can arrive
    /// in either order.
    pub fn subtract(self, remove: Self) -> Vec<Self> {
        let source = self.normalized();
        let remove = remove.normalized();
        let top = source.first.row.max(remove.first.row);
        let bottom = source.last.row.min(remove.last.row);
        let left = source.first.col.max(remove.first.col);
        let right = source.last.col.min(remove.last.col);
        // Disjoint rectangles have no shared cell to remove.
        if top > bottom || left > right {
            return vec![source];
        }
        let mut parts = Vec::with_capacity(4);
        let mut push = |r1, c1, r2, c2| {
            parts.push(Self {
                first: CellCoord { row: r1, col: c1 },
                last: CellCoord { row: r2, col: c2 },
            })
        };
        if source.first.row < top {
            push(source.first.row, source.first.col, top - 1, source.last.col);
        }
        if bottom < source.last.row {
            push(
                bottom + 1,
                source.first.col,
                source.last.row,
                source.last.col,
            );
        }
        if source.first.col < left {
            push(top, source.first.col, bottom, left - 1);
        }
        if right < source.last.col {
            push(top, right + 1, bottom, source.last.col);
        }
        parts
    }

    /// Remove overlap between all input ranges.
    ///
    /// The result is a set of disjoint ranges. Later inputs do not add area
    /// that an earlier input already covers.
    pub fn union_all(ranges: impl IntoIterator<Item = Self>) -> Vec<Self> {
        let mut result = Vec::new();
        for range in ranges {
            let mut pending = vec![range.normalized()];
            for covered in &result {
                pending = pending
                    .into_iter()
                    .flat_map(|part| part.subtract(*covered))
                    .collect();
            }
            result.extend(pending);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(first_row: i32, first_col: i32, last_row: i32, last_col: i32) -> GridRange {
        GridRange {
            first: CellCoord {
                row: first_row,
                col: first_col,
            },
            last: CellCoord {
                row: last_row,
                col: last_col,
            },
        }
    }

    fn cell_count(range: GridRange) -> i64 {
        i64::from(range.last.row - range.first.row + 1)
            * i64::from(range.last.col - range.first.col + 1)
    }

    #[test]
    fn range_subtraction_splits_around_an_intersection() {
        let source = range(1, 1, 3, 3);
        let center = range(2, 2, 2, 2);
        let parts = source.subtract(center);
        assert_eq!(parts.len(), 4);
        assert_eq!(parts.iter().map(|part| cell_count(*part)).sum::<i64>(), 8);
        assert!(parts.iter().all(|part| !part.contains(center.first)));
    }

    #[test]
    fn range_subtraction_returns_the_normalized_source_when_disjoint() {
        let source = range(3, 3, 1, 1);
        assert_eq!(
            source.subtract(range(10, 10, 11, 11)),
            vec![range(1, 1, 3, 3)]
        );
    }

    #[test]
    fn range_union_removes_overlap_between_inputs() {
        let parts = GridRange::union_all([range(1, 1, 3, 3), range(2, 2, 4, 4)]);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts.iter().map(|part| cell_count(*part)).sum::<i64>(), 14);
        assert_eq!(
            GridRange::union_all([range(2, 2, 4, 4), range(1, 1, 3, 3)])
                .iter()
                .map(|part| cell_count(*part))
                .sum::<i64>(),
            14
        );
    }

    #[test]
    fn ranges_intersect_when_they_share_a_cell() {
        assert!(range(1, 1, 2, 2).intersects(range(2, 2, 3, 3)));
        assert!(!range(1, 1, 2, 2).intersects(range(3, 3, 4, 4)));
        // Normalization lets a reverse drag hit a forward range.
        assert!(range(4, 4, 2, 2).intersects(range(1, 1, 3, 3)));
    }
}

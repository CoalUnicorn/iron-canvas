//! Measure complete synchronous size reads with the workspace release profile.
//! Run: `cargo run --release -p iron-canvas-ironcalc --example axis_size_perf -- file.xlsx`.

use std::{env, hint::black_box, time::Instant};

use iron_canvas_ironcalc::{Axis, AxisSizes, SheetIndex, WorksheetAxes};
use ironcalc::import::load_from_xlsx;
use ironcalc_base::UserModel;

fn main() {
    let path = env::args().nth(1).expect("supply an XLSX path");
    let model =
        UserModel::from_model(load_from_xlsx(&path, "en", "UTC", "en").expect("load workbook"));
    let sheet = model.get_model().workbook.worksheet(0).unwrap();
    println!(
        "records: rows={}, columns={}",
        sheet.rows.len(),
        sheet.cols.len()
    );
    for axis in [Axis::Row, Axis::Column] {
        let mut samples = Vec::with_capacity(100);
        for iteration in 0..110 {
            let start = Instant::now();
            black_box(match axis {
                Axis::Row => {
                    AxisSizes::from_model(black_box(&model), SheetIndex::new(0), Axis::Row)
                }
                Axis::Column => {
                    AxisSizes::from_model(black_box(&model), SheetIndex::new(0), Axis::Column)
                }
            })
            .unwrap();
            if iteration >= 10 {
                samples.push(start.elapsed());
            }
        }
        samples.sort_unstable();
        println!(
            "{axis:?} full read: samples={}, median={:?}, p90={:?}",
            samples.len(),
            samples[50],
            samples[90]
        );
    }

    // Include both current size reads and conversion to rounded axis runs.
    let mut samples = Vec::with_capacity(100);
    for iteration in 0..110 {
        let start = Instant::now();
        black_box(WorksheetAxes::from_model(
            black_box(&model),
            SheetIndex::new(0),
        ))
        .unwrap();
        if iteration >= 10 {
            samples.push(start.elapsed());
        }
    }
    samples.sort_unstable();
    println!(
        "Worksheet axes: samples={}, median={:?}, p90={:?}",
        samples.len(),
        samples[50],
        samples[90]
    );
}

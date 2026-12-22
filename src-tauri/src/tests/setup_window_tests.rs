use crate::center_setup_window_in_work_area;

#[test]
fn setup_window_centers_inside_1366_work_area() {
    let bounds = center_setup_window_in_work_area(0, 0, 1366, 728, 1.0);

    assert_eq!(bounds.width, 920.0);
    assert_eq!(bounds.height, 680.0);
    assert_eq!(bounds.x, 223.0);
    assert_eq!(bounds.y, 24.0);
}

#[test]
fn setup_window_uses_monitor_work_area_with_negative_coordinates() {
    let bounds = center_setup_window_in_work_area(-1920, 0, 1920, 1040, 1.0);

    assert_eq!(bounds.width, 920.0);
    assert_eq!(bounds.height, 680.0);
    assert_eq!(bounds.x, -1420.0);
    assert_eq!(bounds.y, 180.0);
}

#[test]
fn setup_window_converts_dpi_scaled_work_area_to_logical_coordinates() {
    let bounds = center_setup_window_in_work_area(0, 0, 2880, 1560, 1.5);

    assert_eq!(bounds.width, 920.0);
    assert_eq!(bounds.height, 680.0);
    assert_eq!(bounds.x, 500.0);
    assert_eq!(bounds.y, 180.0);
}

#[test]
fn setup_window_shrinks_to_small_work_area_without_overflowing() {
    let bounds = center_setup_window_in_work_area(0, 0, 700, 500, 1.0);

    assert_eq!(bounds.width, 700.0);
    assert_eq!(bounds.height, 500.0);
    assert_eq!(bounds.x, 0.0);
    assert_eq!(bounds.y, 0.0);
}

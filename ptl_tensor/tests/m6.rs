use ptl_tensor::{copies, fused::TileUnary as U, GradTape, Idx, Tensor};

#[test]
fn consumed_unique_buffer_reuses_but_aliases_views_and_tape_do_not() {
    let mut x = Tensor::from_vec(vec![-2.0f32, 3.0], &[2]).unwrap();
    let ptr = x.desc().data;
    assert!(x.try_unary_in_place(U::Relu).unwrap());
    assert_eq!(ptr, x.desc().data);
    assert_eq!(x.to_vec::<f32>().unwrap(), [0.0, 3.0]);
    let alias = x.clone();
    assert!(!x.try_unary_in_place(U::Neg).unwrap());
    assert_eq!(alias.to_vec::<f32>().unwrap(), [0.0, 3.0]);
    let mut view = x.slice(&[Idx::step(-1)]).unwrap();
    assert!(!view.try_unary_in_place(U::Neg).unwrap());
    let tape = GradTape::start().unwrap();
    let mut watched = tape.watch(&x).unwrap();
    assert!(!watched.try_unary_in_place(U::Neg).unwrap());
    let loss = watched.mul(&watched).unwrap().sum().unwrap();
    assert_eq!(tape.gradient(&loss, &[&watched]).unwrap()[0].to_vec::<f32>().unwrap(), [0.0, 6.0]);
}

#[test]
fn failed_reuse_keeps_source_and_copy_events_are_attributed() {
    let mut x = Tensor::from_vec(vec![1.0f64, -1.0], &[2]).unwrap();
    assert_eq!(x.try_unary_in_place(U::Sqrt).unwrap_err().diag_code(), "X406");
    assert_eq!(x.to_vec::<f64>().unwrap(), [1.0, -1.0]);
    copies::enable_copy_events(true);
    let alias = x.clone();
    x.data_mut::<f64>().unwrap()[0] = 2.0;
    let events = copies::take_copy_events();
    assert!(events.iter().any(|e| e.code == "P801" && e.reason == "storage is shared" && e.bytes == 16));
    copies::enable_copy_events(false);
    assert_eq!(alias.to_vec::<f64>().unwrap(), [1.0, -1.0]);
}

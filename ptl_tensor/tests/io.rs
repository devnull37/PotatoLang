//! npy / csv I/O tests.

use ptl_tensor::{load_csv, load_npy, parse_csv, read_npy, save_npy, write_npy, CsvOptions, DType, Tensor};

fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ptl_tensor_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn npy_roundtrip_all_dtypes() {
    let ts = vec![
        Tensor::arange(0.0, 12.0, 1.0).unwrap().reshape(&[3, 4]).unwrap(),
        Tensor::randn(&[2, 3, 2]).cast(DType::F64).unwrap(),
        Tensor::from_vec(vec![-1i32, 2, i32::MAX], &[3]).unwrap(),
        Tensor::from_vec(vec![-1i64, 2, i64::MIN], &[3]).unwrap(),
        Tensor::from_vec(vec![true, false], &[2]).unwrap(),
        Tensor::scalar(3.5),
        Tensor::zeros(&[0, 4]),
    ];
    for (i, t) in ts.iter().enumerate() {
        let p = tmp(&format!("t{i}.npy"));
        save_npy(&p, t).unwrap();
        let back = load_npy(&p).unwrap();
        assert_eq!(back.dtype(), t.dtype());
        assert_eq!(back.shape(), t.shape());
        assert_eq!(back.to_f64_vec(), t.to_f64_vec());
        let bytes = std::fs::read(&p).unwrap();
        let hlen = u16::from_le_bytes([bytes[8], bytes[9]]) as usize;
        assert_eq!((10 + hlen) % 64, 0, "header padded to 64 bytes");
    }
    // a strided view is written in logical (C) order
    let x = Tensor::arange(0.0, 6.0, 1.0).unwrap().reshape(&[2, 3]).unwrap().t().unwrap();
    let back = read_npy(&write_npy(&x)).unwrap();
    assert_eq!(back.to_vec::<f32>().unwrap(), vec![0.0, 3.0, 1.0, 4.0, 2.0, 5.0]);
}

fn npy_bytes(descr: &str, fortran: bool, shape: &str, data: &[u8]) -> Vec<u8> {
    let mut h = format!("{{'descr': '{descr}', 'fortran_order': {}, 'shape': {shape}, }}", if fortran { "True" } else { "False" });
    while (10 + h.len() + 1) % 64 != 0 {
        h.push(' ');
    }
    h.push('\n');
    let mut out = b"\x93NUMPY\x01\x00".to_vec();
    out.extend_from_slice(&(h.len() as u16).to_le_bytes());
    out.extend_from_slice(h.as_bytes());
    out.extend_from_slice(data);
    out
}

#[test]
fn npy_foreign_layouts() {
    // uint8 (MNIST-style) loads as i32
    let t = read_npy(&npy_bytes("|u1", false, "(2, 2)", &[0, 255, 7, 8])).unwrap();
    assert_eq!(t.dtype(), DType::I32);
    assert_eq!(t.to_vec::<i32>().unwrap(), vec![0, 255, 7, 8]);
    // int64 labels load as i64 (exact, beyond the f64 range too)
    let data: Vec<u8> = [3i64, -4, i64::MAX].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(read_npy(&npy_bytes("<i8", false, "(3,)", &data)).unwrap().to_vec::<i64>().unwrap(), vec![3, -4, i64::MAX]);
    // Fortran order (2x3): column-major data 0,3,1,4,2,5 means rows [0,1,2],[3,4,5]
    let data: Vec<u8> = [0f64, 3.0, 1.0, 4.0, 2.0, 5.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let f = read_npy(&npy_bytes("<f8", true, "(2, 3)", &data)).unwrap();
    assert_eq!(f.to_vec::<f64>().unwrap(), vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
    // errors
    assert_eq!(read_npy(b"hello").unwrap_err().code(), "tensor.parse");
    assert!(read_npy(&npy_bytes("<f4", false, "(4,)", &[0; 8])).is_err());
    assert!(read_npy(&npy_bytes("<c8", false, "(1,)", &[0; 8])).is_err());
    assert_eq!(load_npy("/nonexistent/x.npy").unwrap_err().code(), "tensor.io");
}

#[test]
fn csv_parsing() {
    let p = tmp("d.csv");
    std::fs::write(&p, "a,b,c\n1,2,3\n4.5, -6 ,7e1\n\n").unwrap();
    let t = load_csv(&p).unwrap();
    assert_eq!(t.shape(), &[2, 3]);
    assert_eq!(t.to_vec::<f32>().unwrap(), vec![1.0, 2.0, 3.0, 4.5, -6.0, 70.0]);
    let opts = CsvOptions { delimiter: ';', header: Some(false), dtype: DType::F64 };
    let t = parse_csv("1;2\n3;4\n", &opts).unwrap();
    assert_eq!((t.dtype(), t.to_vec::<f64>().unwrap()), (DType::F64, vec![1.0, 2.0, 3.0, 4.0]));
    assert_eq!(parse_csv("1,2\n3\n", &CsvOptions::default()).unwrap_err().code(), "tensor.parse");
    assert!(parse_csv("1,2\n3,x\n", &CsvOptions::default()).is_err());
    assert_eq!(parse_csv("", &CsvOptions::default()).unwrap().shape(), &[0, 0]);
}

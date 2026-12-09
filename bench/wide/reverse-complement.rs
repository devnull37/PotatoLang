#![allow(dead_code)]
include!("common.rs");
fn main(){let args:Vec<String>=std::env::args().collect();assert_eq!(args.len(),3);let n:usize=args[1].parse().unwrap();let seed:i64=args[2].parse().unwrap();assert!(n>=1&&n<=10000000&&seed>=0&&seed<139968);println!("{}",reverse_complement(n,seed));}

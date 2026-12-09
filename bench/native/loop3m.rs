fn work(n:i64)->i64 {let mut a=0;for i in 0..n {a=(a+i*7)%1000003;}a}fn main(){println!("{}",work(std::hint::black_box(3000000)));}

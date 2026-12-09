fn fib(n:i64)->i64 {if n<2 {n} else {fib(n-1)+fib(n-2)}}fn rd()->i64{let mut s=String::new();std::io::stdin().read_line(&mut s).unwrap();s.trim().parse().unwrap()}fn main(){println!("{}",fib(rd()));}

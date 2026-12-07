fn main() {
    let path = std::env::args().nth(1).expect("usage: dump <file.nss>");
    let text = String::from_utf8(std::fs::read(&path).expect("read")).expect("utf-8");
    let p = nss_syntax::parse(&text);
    print!("{}", p.debug_tree());
    for e in p.errors() {
        println!("error: {e:?}");
    }
    println!("{} errors", p.errors().len());
}

use std::io::Read;

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let m = lines.iter().position(|l| *l == "====").unwrap();
    let (a, b) = (&lines[..m], &lines[m + 1..]);
    let mut most = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            most[i][j] = if a[i] == b[j] { most[i + 1][j + 1] + 1 } else { most[i + 1][j].max(most[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut all = vec![];
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            all.push(('=', a[i]));
            i += 1;
            j += 1;
        } else if i < a.len() && most[i + 1][j] == most[i][j] {
            all.push(('-', a[i]));
            i += 1;
        } else {
            all.push(('+', b[j]));
            j += 1;
        }
    }
    let mut same = 0;
    for (k, (s, l)) in all.iter().enumerate() {
        let near = k > 0 && all[k - 1].0 != '=' || k + 1 < all.len() && all[k + 1].0 != '=';
        if *s == '=' && !near {
            same += 1;
            continue;
        }
        if same > 0 {
            println!("({same} the same)");
            same = 0;
        }
        println!("{s} {l}");
    }
    if same > 0 {
        println!("({same} the same)");
    }
    let n = |c| all.iter().filter(|x| x.0 == c).count();
    println!("kept={} removed={} added={}", n('='), n('-'), n('+'));
}

pub(crate) fn is_mark(ch: char) -> bool {
    "，。？！、；：,.?!;:".contains(ch)
}

pub(crate) fn insertions(pieces: &[&str], candidate: &str) -> Option<Vec<String>> {
    let original: String = pieces.concat();
    let spoken = |ch: char| !is_mark(ch) && !ch.is_whitespace();
    if !original
        .chars()
        .filter(|&ch| spoken(ch))
        .eq(candidate.chars().filter(|&ch| spoken(ch)))
    {
        return None;
    }
    let mut proposals = vec![String::new(); original.chars().filter(|&ch| spoken(ch)).count() + 1];
    let mut boundary = 0;
    for ch in candidate.chars() {
        if spoken(ch) {
            boundary += 1;
        } else if is_mark(ch) && boundary > 0 && proposals[boundary].is_empty() {
            proposals[boundary].push(ch);
        }
    }
    boundary = 0;
    let mut previous = None;
    for ch in pieces.iter().flat_map(|piece| piece.chars()) {
        if spoken(ch) {
            boundary += 1;
            if previous.is_some_and(|p: char| p.is_ascii_alphanumeric())
                && ch.is_ascii_alphanumeric()
            {
                proposals[boundary - 1].clear();
            }
        } else if is_mark(ch) {
            proposals[boundary].clear();
        }
        previous = Some(ch);
    }
    boundary = 0;
    Some(
        pieces
            .iter()
            .map(|piece| {
                let mut text = String::new();
                for ch in piece.chars() {
                    text.push(ch);
                    if spoken(ch) {
                        boundary += 1;
                        text.push_str(&proposals[boundary]);
                    }
                }
                text
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::insertions;

    #[test]
    fn preserves_existing_spelling_spacing_and_punctuation() {
        assert_eq!(
            insertions(&["嗯嗯", "不错 ", "hello"], "嗯嗯，不错hello。"),
            Some(vec!["嗯嗯，".into(), "不错 ".into(), "hello。".into()])
        );
        assert_eq!(
            insertions(&["嗯，", "三次"], "嗯！三次。"),
            Some(vec!["嗯，".into(), "三次。".into()])
        );
        assert_eq!(insertions(&["我我说了二三次"], "我说了23次。"), None);
    }
}

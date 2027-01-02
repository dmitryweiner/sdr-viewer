//! The keys in another keyboard layout: a letter typed with a Russian or a
//! Hebrew layout on stands for the key's Latin one, by its place.

/// Russian, and what Ukrainian and Belarusian have in its places: each
/// letter under the Latin character of its key.
const RUSSIAN: (&str, &str) = (
    "йцукенгшщзхъфывапролджэячсмитьбюіїўЙЦУКЕНГШЩЗФЫВАПРОЛДЯЧСМИТЬІ",
    "qwertyuiop[]asdfghjkl;'zxcvbnm,.s]oQWERTYUIOPASDFGHJKLZXCVBNMS",
);

/// Hebrew: its keyboard has no capitals, and types `,` `.` `/` by keys of
/// other places, which stay what they are.
const HEBREW: (&str, &str) = ("קראטוןםפשדגכעיחלךףזסבהנמצתץ", "ertyuiopasdfghjkl;zxcvbnm,.");

/// The Latin character of the key `typed` was typed with; itself when it is
/// of no layout known here.
pub fn latin(typed: char) -> char {
    [RUSSIAN, HEBREW]
        .iter()
        .find_map(|(letters, keys)| {
            let at = letters.chars().position(|letter| letter == typed)?;
            keys.chars().nth(at)
        })
        .unwrap_or(typed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_letter_has_its_key() {
        for (letters, keys) in [RUSSIAN, HEBREW] {
            assert_eq!(letters.chars().count(), keys.chars().count());
            assert!(letters.chars().all(|letter| !letter.is_ascii()));
            assert!(keys.is_ascii());
        }
    }

    #[test]
    fn letters_of_other_layouts_are_their_keys_and_latin_ones_themselves() {
        let typed = |text: &str| text.chars().map(latin).collect::<String>();
        assert_eq!(typed("йфд"), "qal");
        assert_eq!(typed("ПЬЧКД"), "GMXRL");
        assert_eq!(typed("хъбю"), "[],.");
        assert_eq!(typed("ךכעמ"), "lfgn");
        assert_eq!(typed("qX!?/5,."), "qX!?/5,.");
    }
}

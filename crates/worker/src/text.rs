//! Transcript policy shared by every engine.
pub fn ukrainian_cleanup(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ы' => 'и',
            'Ы' => 'И',
            'э' | 'ё' => 'е',
            'Э' | 'Ё' => 'Е',
            'ъ' | 'Ъ' => '\'',
            c => c,
        })
        .collect()
}

//! Operasi ekonomi murni untuk game (koin / exp).

pub fn add_coins(saldo: i64, amount: i64) -> i64 {
    saldo.saturating_add(amount).max(0)
}

pub fn add_exp(exp: i64, amount: i64) -> i64 {
    exp.saturating_add(amount).max(0)
}

pub const EXP_PER_LEVEL: i64 = 10_000;

pub fn calculate_level(exp: i64) -> i64 {
    exp.div_euclid(EXP_PER_LEVEL) + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------ add_coins

    #[test]
    fn add_coins_positif_tambah_saldo() {
        assert_eq!(add_coins(100, 50), 150);
    }

    #[test]
    fn add_coins_negatif_kurang_saldo() {
        assert_eq!(add_coins(100, -30), 70);
    }

    #[test]
    fn add_coins_negatif_lebih_dari_saldo_tetap_nol() {
        assert_eq!(add_coins(5, -10), 0);
    }

    #[test]
    fn add_coins_nol_tidak_mengubah() {
        assert_eq!(add_coins(42, 0), 42);
    }

    // ------------------------------------------------ add_exp

    #[test]
    fn add_exp_positif_tambah_exp() {
        assert_eq!(add_exp(1000, 500), 1500);
    }

    #[test]
    fn add_exp_negatif_kurang_exp() {
        assert_eq!(add_exp(1000, -300), 700);
    }

    #[test]
    fn add_exp_negatif_lebih_dari_exp_tetap_nol() {
        assert_eq!(add_exp(5, -10), 0);
    }

    // ------------------------------------------------ calculate_level

    #[test]
    fn calculate_level_nilai_awal_user_baru() {
        // User baru exp = 0 -> level 1.
        assert_eq!(calculate_level(0), 1);
    }

    #[test]
    fn calculate_level_batas_level_exp() {
        assert_eq!(calculate_level(9_999), 1);
        assert_eq!(calculate_level(10_000), 2);
        assert_eq!(calculate_level(99_999), 10);
        assert_eq!(calculate_level(100_000), 11);
    }

    #[test]
    fn calculate_level_negatif() {
        assert_eq!(calculate_level(-1), 0);
        assert_eq!(calculate_level(-10_000), 0);
        assert_eq!(calculate_level(-10_001), -1);
    }
}

//! The news the server writes itself, with the names (`clan.NEWS_TEXT`): the client's own texts leave them out.

/// Kind -> language -> text (`{user}`: the pilot, `{clan}`: the other clan). English comes first.
const NEWS: [(&str, [(&str, &str); 8]); 7] = [
    (
        "found",
        [
            ("en", "The clan was founded by {user}."),
            ("fr", "Clan fondé par {user}."),
            ("de", "Der Clan wurde von {user} gegründet."),
            ("es", "Clan fundado por {user}."),
            ("pl", "Klan założony przez {user}."),
            ("pt", "Clã fundado por {user}."),
            ("ru", "Клан основан пилотом {user}."),
            ("tr", "Klan {user} tarafından kuruldu."),
        ],
    ),
    (
        "left",
        [
            ("en", "{user} left the clan."),
            ("fr", "{user} a quitté le clan."),
            ("de", "{user} hat den Clan verlassen."),
            ("es", "{user} ha dejado el clan."),
            ("pl", "{user} opuścił klan."),
            ("pt", "{user} saiu do clã."),
            ("ru", "{user} покинул клан."),
            ("tr", "{user} klandan ayrıldı."),
        ],
    ),
    (
        "leader",
        [
            ("en", "{user} is the new clan leader."),
            ("fr", "{user} est le nouveau chef du clan."),
            ("de", "{user} ist der neue Clanleiter."),
            ("es", "{user} es el nuevo líder del clan."),
            ("pl", "{user} jest nowym przywódcą klanu."),
            ("pt", "{user} é o novo líder do clã."),
            ("ru", "{user} - новый глава клана."),
            ("tr", "{user} klanın yeni lideri."),
        ],
    ),
    (
        "war",
        [
            ("en", "The clan {clan} declared war on your clan."),
            ("fr", "Le clan {clan} a déclaré la guerre à votre clan."),
            ("de", "Der Clan {clan} hat eurem Clan den Krieg erklärt."),
            ("es", "El clan {clan} ha declarado la guerra a tu clan."),
            ("pl", "Klan {clan} wypowiedział wojnę twojemu klanowi."),
            ("pt", "O clã {clan} declarou guerra ao teu clã."),
            ("ru", "Клан {clan} объявил войну вашему клану."),
            ("tr", "{clan} klanı klanınıza savaş ilan etti."),
        ],
    ),
    (
        "war2",
        [
            ("en", "Your clan declared war on the clan {clan}."),
            ("fr", "Votre clan a déclaré la guerre au clan {clan}."),
            ("de", "Euer Clan hat dem Clan {clan} den Krieg erklärt."),
            ("es", "Tu clan ha declarado la guerra al clan {clan}."),
            ("pl", "Twój klan wypowiedział wojnę klanowi {clan}."),
            ("pt", "O teu clã declarou guerra ao clã {clan}."),
            ("ru", "Ваш клан объявил войну клану {clan}."),
            ("tr", "Klanınız {clan} klanına savaş ilan etti."),
        ],
    ),
    (
        "peace",
        [
            ("en", "The clan {clan} ended the war with your clan."),
            (
                "fr",
                "Le clan {clan} a mis fin à la guerre contre votre clan.",
            ),
            (
                "de",
                "Der Clan {clan} hat den Krieg mit eurem Clan beendet.",
            ),
            ("es", "El clan {clan} ha terminado la guerra con tu clan."),
            ("pl", "Klan {clan} zakończył wojnę z twoim klanem."),
            ("pt", "O clã {clan} terminou a guerra com o teu clã."),
            ("ru", "Клан {clan} закончил войну с вашим кланом."),
            ("tr", "{clan} klanı klanınızla savaşı bitirdi."),
        ],
    ),
    (
        "peace2",
        [
            ("en", "Your clan ended the war with the clan {clan}."),
            (
                "fr",
                "Votre clan a mis fin à la guerre contre le clan {clan}.",
            ),
            ("de", "Euer Clan hat den Krieg mit dem Clan {clan} beendet."),
            ("es", "Tu clan ha terminado la guerra con el clan {clan}."),
            ("pl", "Twój klan zakończył wojnę z klanem {clan}."),
            ("pt", "O teu clã terminou a guerra com o clã {clan}."),
            ("ru", "Ваш клан закончил войну с кланом {clan}."),
            ("tr", "Klanınız {clan} klanıyla savaşı bitirdi."),
        ],
    ),
];

/// The text of a news kind in the pilot's language, English otherwise; `None`: the text was written by a pilot.
pub fn news(kind: &str, lang: &str, user: &str, clan: &str) -> Option<String> {
    let (_, forms) = NEWS.iter().find(|(k, _)| *k == kind)?;
    let form = forms
        .iter()
        .find(|(l, _)| *l == lang)
        .unwrap_or(&forms[0])
        .1;
    Some(form.replace("{user}", user).replace("{clan}", clan))
}

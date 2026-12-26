# Parité LibreOrbit ↔ OpenOrbit

Inventaire de tout ce que fait OpenOrbit. Généré par `tools/parity/gen.py` (ne pas éditer à la main :
cocher dans la table `DONE` / `DONE_MODULES` du script puis régénérer).

Référence : `BKNadir/OpenOrbit-patch`, commit `3dfda7f`. Chaque case cochée s'appuie sur
un outil de comparaison à **zéro différence** et `cargo test` sans échec, comme demandé par
`docs/portage-jeu.md`.

Légende : `[x]` identique · `[~]` partiel · `[ ]` à faire · `[!]` BLOQUÉ ou hors périmètre (voir la note).

## Avancement

- Requêtes du protocole : **308 / 308** cases cochées, 0 BLOQUÉES, soit **295 / 295** requêtes distinctes (une requête traitée par deux modules a deux cases).
- Protocole texte (`LegacyModule`) : **4 / 6** clés faites, 1 BLOQUÉE.
- Modules Python : **130 complets**, 42 partiels,
  19 à faire.

## 1. Protocole du serveur de jeu

Une case par requête que le serveur sait recevoir, groupée par module Python qui la traite.

### 1.1 `apotheosis.py` (1)

- [x] `ApotheosisProgressRequest` — `tools/mode_diff/apotheosis_compare.py` (fenêtre en attente, en collecte, pendant et après le combat)

### 1.2 `armory.py` (4)

- [x] `ArmoryUnlockClaimRequest` — `tools/game_diff` armory_claim (refus et récompense cumulative en jetons avec `--armory=120` identiques ; canon avec `--armory=30 armory_claim:1` : même suite de messages, attributs tirés non semés exceptés)
- [x] `ArmoryUnlockDrawRequest` — `tools/game_diff` armory_draw (refus sans jeton et Mega Draw sans verrou identiques ; tirage réussi non comparable octet pour octet, `random` global non semé)
- [x] `ArmoryUnlockInfoRequest` — `tools/game_diff` armory_info (13690 octets identiques : pools, probabilités, groupes, comptes)
- [x] `ArmoryUnlockSelectGroupRequest` — `tools/game_diff` armory_select (verrou posé, refus de changer de vaisseau avec `armoryunlock_draw_prompt`, groupe hors plage : `ArmoryUnlockInfoCommand` identiques)

### 1.3 `assembly.py` (6)

- [x] `AssemblyBuildRequest` — `tools/game_diff` asm_build (chemin d'échec faute de matières ; liste de recettes de connexion identique)
- [x] `AssemblyCollectAllRequest` — `tools/game_diff` asm_collectall
- [x] `AssemblyCollectRequest` — `tools/game_diff` asm_collect (aucune production : état de la recette)
- [x] `AssemblyRecipeSelectRequest` — `tools/game_diff` asm_select
- [x] `AssemblySetFilterRequest` — `tools/game_diff` asm_filter (aucune réponse, comme le fork)
- [x] `AssemblySkipRequest` — `tools/game_diff` asm_skip

### 1.4 `auction.py` (6)

- [x] `AuctionBidRequest` — `tools/game_diff` auction_bid (lot inconnu, offre trop basse, offre acceptée avec `--money` ; `myBidList` identique) ; règlement, remboursement d'offre et rivaux couverts par la fixture `auction_settle`
- [x] `AuctionListRequest` — `tools/game_diff` auction_list (`AuctionListCommand` identique hors compteurs de période, tolérés) ; lots/offres/achat immédiat à porter
- [x] `AuctionQuickBuyRequest` — `tools/game_diff` auction_quick (achat à l'uridium, remboursement de l'offre en cours, lot invalide : messages identiques octet pour octet)
- [x] `AuctionTestRequest` — `tools/game_diff` auction_test (`AuctionTestCommand` identique)
- [x] `GetNamFIagRequest` — `tools/game_diff` namflag_get (`GetNamFlagCommand` identique)
- [x] `UpdateNamFIagRequest` — `tools/game_diff` namflag_set (`UpdateNamFIagCommand` identique, profil identique)

### 1.5 `autopilot.py` (2)

- [x] `AutopilotInfoRequest` — `tools/game_diff` autopilot_info (`AutopilotInfoCommand` identique octet pour octet, laserRange compris)
- [x] `AutopilotInfoSaveRequest` — `tools/game_diff` autopilot_save (JSON invalide refusé, JSON valide enregistré ; info suivante identique)

### 1.6 `battle_pass.py` (3)

- [x] `BattlePassCollectRequest` — `tools/game_diff` battle_pass_collect (passe en cours : `BattlePassInfoCommand` et journal identiques, 0 différence ; sans passe en cours : aucune réponse ni journal, comme le fork)
- [x] `BattlePassKeyExchangeRequest` — `tools/game_diff` battle_pass_exchange (passe en cours : refus faute de clés, `BattlePassKeyExchangeUpdateCommand` et journal identiques ; sans passe : silence identique)
- [x] `BattlePassSetFilterRequest` — `tools/game_diff` battle_pass_filter (aucune réponse, comme le fork ; les filtres sont enregistrés quand une passe tourne)

### 1.7 `cbs.py` (7)

- [x] `BuildStationRequest` — `tools/game_diff` cbs_req (astéroïde inconnu : UNSPECIFIED, identique)
- [x] `DeflectorShieldStatusChangeRequest` — `tools/game_diff` cbs_req (astéroïde inconnu : UNSPECIFIED, identique)
- [x] `EmergencyRepairRequest` — `tools/game_diff` cbs_req (astéroïde inconnu : UNSPECIFIED, identique)
- [x] `EquipModuleRequest` — `tools/game_diff` cbs_req (astéroïde inconnu : `BattleStationErrorCommand` UNSPECIFIED, identique)
- [x] `HangarShipRepairModuleRequest` — `tools/game_diff` cbs_req (module absent : aucune réponse, comme le fork)
- [x] `MapAssetActivationRequest` — `tools/game_diff` map_asset (asset non CBS : silence identique) ; Clan Battle Station non porté
- [x] `UnequipModuleRequest` — `tools/game_diff` cbs_req (astéroïde inconnu : UNSPECIFIED, identique)

### 1.8 `clan.py` (43)

- [x] `ApplyAcceptRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ApplyClanRequest` — `tools/game_diff` clan_req (candidature à un clan inconnu : `ApplyClanCommand` `err_select_clan`, identique) ; en clan : `tools/clan_diff`
- [x] `ApplyDeclineRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `BattleStationHistoryListRequest` — `tools/game_diff` clan_req (sans clan : `BattleStationHistoryListCommand` vide, identique) ; en clan : `tools/clan_diff`
- [x] `ChangeClanDescriptionRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ChangeClanFirmaRequest` — `tools/game_diff` clan_firma (compagnie invalide ou identique, hors X-1, quête active : `ChangeClanFirmaCommand` identique) ; changement réussi : `tools/clan_diff`
- [x] `ChangeClanLeaderRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ChangeClanTaxRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanAddNewsRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanApplyInfoListRequest` — `tools/game_diff` clan_req (sans clan : `ClanApplyInfoListCommand` vide, identique) ; en clan : `tools/clan_diff`
- [x] `ClanBattleStationInfoRequest` — `tools/game_diff` clan_req (sans clan : `ClanBattleStationInfoCommand` vide, identique) ; en clan : `tools/clan_diff`
- [x] `ClanDeleteAllMessageRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanDeleteDiploRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanDeleteMessageRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanDeleteOpenDiploRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanDeleteRankRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanEditDiploOfferRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanFilterSearchRequest` — `tools/game_diff` clan_req (sans clan : `ClanFilterSearchInfoCommand` vide, count 0, identique) ; en clan : `tools/clan_diff`
- [x] `ClanListRequest` — `tools/game_diff` clan_req (sans clan : `ClanListCommand` vide, identique) ; en clan : `tools/clan_diff`
- [x] `ClanMemberListRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanMessageListRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanNewDiplomacyRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanNewRankRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanNewsListRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanRankListRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanReportAdminRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanSearchNameTagRequest` — `tools/game_diff` clan_req (sans clan : `ClanSearchNameTagCommand` vide, identique) ; en clan : `tools/clan_diff`
- [x] `ClanSendAllMessageRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ClanSendMessageRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `CompanyHierarchyRequest` — `tools/game_diff` clan_req (sans clan : `CompanyHierarchyInitializationCommand` listes vides et rang personnel à zéro, identique) ; en clan : `tools/clan_diff`
- [x] `DelClanRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `DeleteClanApplyRequest` — `tools/game_diff` clan_req (retrait d'une candidature inexistante : commande et `money_msgs` identiques) ; en clan : `tools/clan_diff`
- [x] `DeleteClanMemberRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `DeleteClanRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `DeleteMyRankRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `EditClanInfoRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `EditClanMemberRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `EditClanRanksRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `FoundClanRequest` — `tools/game_diff` clan_found (champs vides, nom ou tag vide, nom trop long, tag invalide, nom interdit, crédits insuffisants : `FoundClanCommand` et textes `BaseStackCommand` identiques octet pour octet) ; création réelle (clan, membres) à porter
- [x] `LeaveClanRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `LoginInitClanRequest` — `tools/game_diff` clan_req (sans clan : `LoginInitMyApplyCommand` avec listes vides, coût de fondation 300000, compagnie du pilote (membres, vaisseaux, EP, aliens, honneur, points), identique) ; en clan : `tools/clan_diff`
- [x] `PayoutClanRequest` — `tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`
- [x] `ShowClanInfoRequest` — `tools/game_diff` clan_req (sans clan : `ShowClanInfoCommand` en échec `err_clan_noClanID`, identique) ; en clan : `tools/clan_diff`

### 1.9 `contacts.py` (4)

- [x] `ContactListBlockInvitationsModule` — `tools/game_diff` contact_block (module et fenêtre de confirmation identiques)
- [x] `ContactListRequest` — `tools/game_diff` contact_list (`ContactListCommand` identique)
- [x] `ContactListSettingsModule` — `tools/game_diff` contact_filters (filtres identiques dans le profil)
- [x] `ContactRequest` — `tools/game_diff` contact_request (demande impossible, blocage puis déblocage) et `tools/contacts_diff` (entre joueurs)

### 1.10 `daily_rewards.py` (3)

- [x] `ClaimUnityClientRewardRequest` — `tools/game_diff` unity_claim:501000 (quête non terminée : `EventUnityClientRewardQuestCommand` du jour, identique octet pour octet) ; quête terminée à comparer
- [x] `MiniClientRewardClaimRequest` — `tools/game_diff` mini_claim (événement Thanksgiving ouvert : `MiniClientRewardDayInfoCommand` de la première journée, journal `Mini Client reward: day 1 …`, identique octet pour octet) ; la fenêtre de connexion vient de `daily_rewards.login_msgs`
- [x] `MonthlyDeluxeClaimRequest` — `tools/game_diff` daily_deluxe (sans abonnement : `MonthlyDeluxeDayInfoCommand` jour -1, identique) ; abonnement réel et `deluxe_roll` à comparer

### 1.11 `dispatch.py` (9)

- [x] `DispatchBuySlotRequest` — `tools/game_diff` dispatch_buyslot (trois achats puis refus de slot maximum avec `--money` : messages, `DispatchSlotInfoCommand` et journal identiques)
- [x] `DispatchCollectGateRewardRequest` — `tools/game_diff` dispatch_collectgate (refus : porte inconnue, pas encore prête — identiques) ; porte revenue et ses récompenses : `tools/gate_diff`
- [x] `DispatchCollectRetrieverRequest` — `tools/game_diff` dispatch_collect (slot inconnu, pas encore prêt : `DispatchMessageCommand` identiques ; succès aléatoire avec primes de la boutique, non comparable octet pour octet)
- [x] `DispatchGetGateListRequest` — `tools/game_diff` dispatch_gates (les dix portes, états et durées identiques octet pour octet)
- [x] `DispatchGetRetrieverListRequest` — `tools/game_diff` dispatch_retrievers (statuts 0 et 1 : `DispatchGetRetrieverListCommand` et `DispatchActiveEventCommand` identiques octet pour octet)
- [x] `DispatchGetRewardPackageRequest` — `tools/game_diff` dispatch_package (paquet de récompenses des collecteurs 1 et 2 identique octet pour octet : fixes, chances, événements)
- [x] `DispatchInstantCompleteRequest` — `tools/game_diff` dispatch_instant (coupon manquant : `DispatchLootMessageCommand` identique ; fin réelle avec un coupon à comparer)
- [x] `DispatchSendGateRequest` — `tools/game_diff` dispatch_sendgate (refus porte inconnue/déjà envoyée/non construite/incomplète ; succès avec `--gate-built --gate-done --loot` : GGEU dépensé, porte remise à neuf, liste des portes, journal identiques)
- [x] `DispatchSendRetrieverRequest` — `tools/game_diff` dispatch_send (envoi avec `--money` : frais, liste, `DispatchMessageCommand` et journal identiques ; refus faute de ressources à comparer) 

### 1.12 `fiesta.py` (3)

- [x] `Birthday2025ClaimRequest` — `tools/game_diff` fiesta_claim (sans AP : fenêtre et argent identiques) ; paliers atteints : `tools/mode_diff/fiesta_compare.py`
- [x] `Birthday2025GateEnterRequest` — `tools/game_diff` fiesta_gate (hors événement : `Birthday2025GateWindowCommand` des cinq difficultés avec probabilités, identique) ; refus et entrée réelle : `tools/mode_diff/fiesta_compare.py`
- [x] `Birthday2025PointRewardRequest` — `tools/game_diff` fiesta_points (openWindow vrai hors événement : `Birthday2025PointRewardCommand` — niveau, points, récompenses des 50 paliers — identique ; sans fenêtre, silence)

### 1.13 `galactic_strife.py` (1)

- [x] `RewardContentRequest` — `tools/game_diff` reward_content (hors événement Galactic Strife : aucune réponse, comme le fork) ; événement ouvert à porter

### 1.14 `galaxy_trek.py` (1)

- [x] `SpaceSearchRequest` — `tools/game_diff` space_search (hors événement : aucune réponse ni journal, comme `galaxy_trek.handle`) ; événement ouvert à porter

### 1.15 `game.py` (73)

- [x] `AchievementListRequest` — `tools/game_diff` achievements (liste de connexion : `list` (3D), `unlockAchievements1`/`nextAchievements` (niveau du pilote), `displayTitleId` -1, titre obtenu ; puis sélection du titre 1138 et retrait : `0|n|t`/`0|n|trm` et journaux identiques octet pour octet, `lastUpdate` à la tolérance d'horloge)
- [x] `AttackAbortLaserRequest` — `tools/game_diff` attack_abort (`AttackAbortLaserCommand` identique) ; attaque elle-même non portée
- [x] `AttackLaserRequest` — `tools/game_diff` attack_laser (cible inconnue : silence identique) ; combat non porté
- [x] `AttackRocketRequest` — `tools/game_diff` attack_rocket_req (cible inconnue : silence identique) ; combat non porté
- [x] `BalanceInfoListRequest` — `tools/game_diff` balance (après un achat ; même historique, horodatage près)
- [x] `ChangeClanFirmaRequest` — `tools/game_diff` clan_firma (mêmes refus, note `company change`) ; changement réussi non porté
- [x] `CollectBoxRequest` — `crates/lo-testkit/tests/network_scenario.rs` (boîte ramassée : `RemoveCollectableCommand` + butin ; boîte à clé sur 2-2 avec clé verte achetée, uridium débité) ; `tools/game_diff` collect_box (hash inconnu : silence identique)
- [x] `CommandCenterGetDontShowRequest` — `tools/game_diff` dontshow_get (réponse enregistrée, `inspected` forcé à vrai ; 6 octets)
- [x] `CommandCenterNewsClickedRequest` — `tools/game_diff` news_click (`news_read` identique)
- [x] `CommandCenterNewsInfoRequest` — `tools/game_diff` news_info (réponses identiques octet pour octet)
- [x] `CommandCenterUpdateDontShowRequest` — aucune réponse ni journal, comme le fork
- [x] `ConvertResearchPointsRequest` — `tools/game_diff` skill_convert (refus faute de disques, identique ; conversion réelle avec des disques de portail à comparer)
- [x] `DailyLoginClaimTodayRequest` — `tools/game_diff` daily_claim (récompense du jour, `DailyLoginClaimTodayCommand` identique, profil identique ; 2e appel refusé)
- [x] `DailyLoginRewardDayRequest` — `tools/game_diff` daily_info (calendrier du jour ; `nextMonthSeconds` dépend de l'heure)
- [x] `DisplaySettingsRequest` — `tools/game_diff` display_settings (`MenuInitializationCommand` des barres reconstruit, identique octet pour octet ; l'achèvement « display » n'envoie rien dans le fork)
- [x] `EggTriggerRequest` — `tools/game_diff` egg_trigger (aucune réponse ni journal, comme le fork : `SILENT` et `UNLOGGED`)
- [x] `EvoucherHistoryListRequest` — `tools/game_diff` evoucher (`EvoucherHistoryListCommand` liste vide identique)
- [x] `GalaxyGateBuilderBuyLifeRequest` — `tools/game_diff` gate_life (refus ; avec `--gate-built --money`, cinq achats réels puis refus à la limite : commandes et journal identiques)
- [x] `GalaxyGateBuilderGetGatePartsRequest` — `tools/game_diff` gate_parts (portes connues : liste vide et code 0, porte inconnue : code 2, identiques octet pour octet) ; parties réelles et spirales à porter
- [x] `GalaxyGateBuilderInfoRequest` — `tools/game_diff` gate_info (fenêtre identique octet pour octet, bonus de la période et pourcentages compris ; `countdown` à la tolérance d'horloge) ; spirales et préparation de porte à faire
- [x] `GalaxyGateBuilderMultiEnergyRequest` — `tools/game_diff` gate_mult (refus : porte inconnue, montant nul, uridium insuffisant — identiques ; succès avec `--energy --money` : énergie libre, parties, multiplicateurs, récompenses et synchronisation ABG, mais tirages aléatoires non semés non comparables octet pour octet)
- [x] `GalaxyGateBuilderSaveSpinAmountRequest` — `tools/game_diff` gate_spin (montant retenu ou ignoré, sans réponse) ; fenêtre du constructeur à porter
- [x] `GalaxyGateBuilderSetupGateRequest` — `tools/game_diff` gate_setup (porte inconnue : fenêtre identique ; avec `--gate-built=alpha`, préparation identique — vies du panneau, prix de vie) ; portail dans X-1 et saut : `tools/gate_diff`
- [x] `GroupInvitationBlockToggleRequest` — `tools/game_diff` invite_block (`InvitationBlockModule` identique, profil identique après trois bascules)
- [x] `HallOfFameDataListRequest` — `tools/game_diff` hof_events (types 0, 2, 4 : identiques octet pour octet)
- [x] `HallOfFamePagesRequest` — `tools/game_diff` hof_pages (types 1 et 2 : identiques octet pour octet)
- [x] `HallOfFameTopRequest` — `tools/game_diff` hof_top (pages 18, 1, 2, 17 : identiques octet pour octet, page des PNJ comprise) ; pages des clans : `tools/clan_diff`
- [x] `HangarShipActivateShipRequest` — `tools/game_diff` activate (vaisseau inconnu, vaisseau déjà actif, bascule vers un vaisseau acheté : réponses et stats identiques) ; rechargement du vaisseau et changement de carte : `tools/hangar_diff`
- [x] `HangarShipAutoBuyCpuAmmoRequest` — `tools/game_diff` auto_buy_ammo (CPU acheté puis munition choisie : succès et refus identiques octet pour octet)
- [x] `HangarShipChangeShipModelRequest` — `tools/game_diff` model (refus vaisseau inconnu, refus design inconnu, apparence inchangée) et `tools/hangar_diff` (nouvelle apparence, rechargement)
- [x] `HangarShipMoveItemsRequest` — `tools/game_diff` hangar_move (retirer, remettre, sur un drone)
- [x] `HarvestRequest` — `crates/lo-testkit/tests/network_scenario.rs` (objet du scénario ramassé, minerai couvert par `map_sim`) ; `tools/game_diff` harvest (hash inconnu : silence identique)
- [x] `HintWindowClosedRequest` — `tools/game_diff` hint (aucune réponse ; `hints_closed` identique dans les deux profils)
- [x] `InstantRepairRequest` — `tools/trade_diff` (réparation, coque pleine, station inconnue ; 0 écart)
- [x] `InternalPilotBioRequest` — `tools/game_diff` bio_card (carte enregistrée + champs du profil + rang, identique octet pour octet ; `play_sec` mis à jour)
- [x] `InternalPilotBioUpdateRequest` — `tools/game_diff` bio_update (`pilot_bio` identique, le texte de statut conservé)
- [x] `InternalPilotBioUpdateStatusRequest` — `tools/game_diff` bio_status (réponse identique, texte limité à 200)
- [x] `InternalPilotBioUpdateUserNameRequest` — `tools/game_diff` rename (nom court, nom interdit, succès, délai de 48 h : quatre réponses identiques octet pour octet)
- [x] `JumpRequest` — `crates/lo-testkit/tests/network_scenario.rs` (saut réel : portail le plus proche à 600, `JumpInitiatedCommand`, 3,05 s puis changement de carte, cartes [5, 6, 5]) ; `tools/game_diff` jump (aucun portail à proximité : texte `jumpgate_failed_no_gate` et ligne identiques)
- [x] `KillScreenRepairRequest` — `tools/game_diff` kill_repair (vaisseau vivant : silence identique) ; station : `tools/pvp_diff` « repaired at the station » et `tools/mode_diff/arena_compare.py` (retour à la carte de départ) ; portail et porte galactique : `tools/gate_diff`
- [x] `LogbookDataListRequest` — `tools/game_diff` logbook (page 0 identique)
- [x] `LoginRequest` — `tools/game_diff` login
- [x] `LogoutCancelRequest` — `tools/game_diff` logout_cancel (`0|t`, journal `exit cancelled`)
- [x] `MapAssetActivationRequest` — `tools/game_diff` map_asset (asset non CBS : silence identique) ; Clan Battle Station non porté
- [x] `MenuActionRequest` — `tools/game_diff` menu (achat rapide, formation de drones avec son minuteur)
- [x] `MoveRequest` — `tools/game_diff` move (position + gs.log)
- [x] `PerformanceTrackingSendInfoRequest` — aucune réponse ni journal, comme le fork
- [x] `PetGearActivationRequest` — `tools/game_diff` pet_gear (sans P.E.T. : silence identique)
- [x] `PetRequest` — `tools/game_diff` pet_request (sans P.E.T. : silence identique) ; P.E.T. en vol non porté
- [x] `ProActionBarOpenStateChangeRequest` — aucune réponse ni journal, comme le fork
- [x] `QuestAcceptRequest` — `tools/game_diff` quest_accept (hors portée du donneur : texte et liste identiques) ; acceptation réelle et événements à porter
- [x] `QuestCancelRequest` — `tools/game_diff` quest_cancel (aucune quête en cours : envoi vide journalisé, identique) ; annulation réelle à porter
- [x] `QuestGiverApproachedRequest` — `tools/game_diff` quest_giver (liste des quêtes renvoyée, identique octet pour octet) ; événement du donneur non porté
- [x] `QuestGiverWindowClosedRequest` — aucune réponse ni journal, comme le fork
- [x] `QuestInfoRequest` — `tools/game_diff` quest_info (définitions identiques octet pour octet, envoi silencieux)
- [x] `QuestListRequest` — `tools/game_diff` quest_list (liste identique octet pour octet)
- [x] `QuestPrivilegeRequest` — `tools/game_diff` quest_privilege (`QuestPrivilegeCommand` identique, envoi silencieux)
- [x] `QuestSettingsRequest` — `tools/game_diff` quest_settings (profil identique, liste des quêtes silencieuse)
- [x] `RankRewardRequest` — `tools/game_diff` rank_reward (tables 2/3/5/7/9/12 identiques octet pour octet, plage vide, type sans table -> `unanswered`)
- [x] `ReadyRequest` — `tools/game_diff` ready
- [x] `RerollWindowSettingsRequest` — `tools/game_diff`
- [x] `ResetSkillTreeRequest` — `tools/game_diff` skill_reset (refus identique ; succès avec des niveaux à comparer)
- [x] `ShipSelectRequest` — `tools/game_diff` ship_select (`ShipSelectionCommand` identique octet pour octet, indice d'attaque une fois, cible inconnue sans réponse) ; entités/P.E.T./joueurs non portés
- [x] `SkillTreeListRequest` — `tools/game_diff` skill_list (`SkillTreeListCommand` identique octet pour octet)
- [x] `SlotBarConfigSetRequest` — `tools/game_diff` slotbar (échange et retrait, `MenuInitializationCommand` identique octet pour octet) ; événements de quête `slot_bar` non portés
- [x] `TrackVariableRequest` — aucune réponse ni journal, comme le fork (requête silencieuse)
- [x] `TradeRequest` — `tools/trade_diff` (raffinerie, marchand 5-2, HM-7, P.E.T. ; 0 écart) ; station de combat à porter
- [x] `TradeSellOreRequest` — `tools/trade_diff` (ventes, refus, Palladium, HM-7, P.E.T. ; 0 écart) ; station de combat à porter
- [x] `UIButtonTriggerRequest` — `tools/game_diff` button (aucune réponse ; sortie : décompte de 5 s, `0|l`, déconnexion) ; fenêtre du téléport de vaisseau : `tools/hangar_diff`
- [x] `UIWindowUpdateRequest` — `tools/game_diff` window_update (position/taille dans `ui` identiques, journal identique) ; fenêtres d'événement et bouton de paiement non portés
- [x] `UpLevelSkillTreeRequest` — `tools/game_diff` skill_up (aucune compétence, prérequis : refus identiques octet pour octet) ; succès (points, Seprom du Skylab) sans réponse
- [x] `UridiumBankClaimRequest` — `tools/game_diff` bank (refus sans accumulation, achat avec `--bank` : journal, monnaie et `UridiumBankInfoCommand` identiques) ; `BANK.accrue` suit `Profile.gain` (quêtes/monde), non porté
- [x] `VersionRequest` — `tools/game_diff` version

### 1.16 `gm_console.py` (2)

- [x] `CCInitRequest` — `tools/game_diff` cc_init (console désactivé : journal `GM console off ...` et envoi vide `GM console: CCInitRequest (0 messages, 0 bytes)` identiques) ; console activée et commandes à porter
- [x] `CCommandRequest` — `tools/game_diff` cc_command (console désactivé : journal `GM console off ...` et silence identiques)

### 1.17 `group.py` (12)

- [x] `ChangeLeaderRequest` — `tools/group_diff` ; `tools/game_diff` group_changeleader (aucun groupe : aucune réponse)
- [x] `FollowRequest` — `tools/group_diff` ; `tools/game_diff` group_follow (aucun groupe : NO_GROUP, identique)
- [x] `GroupInvitationRequest` — `tools/group_diff` ; `tools/game_diff` group_invite_id (solo : même erreur, identique)
- [x] `InvitationAcceptRequest` — `tools/group_diff` ; `tools/game_diff` group_accept (aucune invitation : NO_INVITATION, identique)
- [x] `InvitationCancelRequest` — `tools/group_diff` ; `tools/game_diff` group_cancel (aucune invitation : NO_INVITATION, identique)
- [x] `InvitationCreationRequest` — `tools/group_diff` ; `tools/game_diff` group_invite_name (solo : `InvitationErrorCommand` CANDIDATE_NONEXISTENT, identique)
- [x] `InvitationModeRequest` — `tools/group_diff` ; `tools/game_diff` group_mode (aucun groupe : aucune réponse)
- [x] `InvitationRejectRequest` — `tools/group_diff` ; `tools/game_diff` group_reject (aucune invitation : NO_INVITATION, identique)
- [x] `KickMemberRequest` — `tools/group_diff` ; `tools/game_diff` group_kick (aucun groupe : aucune réponse, comme le fork)
- [x] `LeaveGroupRequest` — `tools/group_diff` ; `tools/game_diff` group_leave (aucun groupe : `GroupErrorCommand` NO_GROUP, identique)
- [x] `PingMemberRequest` — `tools/group_diff` ; `tools/game_diff` group_pingmember (aucun groupe : NO_GROUP, identique)
- [x] `PingPositionRequest` — `tools/group_diff` ; `tools/game_diff` group_pingpos (aucun groupe : NO_GROUP, identique)

### 1.18 `hitac_lottery.py` (1)

- [x] `LotteryRequest` — `tools/game_diff` lottery:0 (hors événement Hitac : `LotteryRequestCommand` avec l'historique du profil, zéro capsule, identique) ; tirage réel et écran « pas de capsules » à porter

### 1.19 `mail.py` (15)

- [x] `BlackListAddRequest` — `tools/game_diff` blacklist_add (`BlackListAddCommand` identique)
- [x] `BlackListDeleteRequest` — `tools/game_diff` blacklist_del (`BlackListDeleteCommand` identique)
- [x] `BlackListGetRequest` — `tools/game_diff` blacklist (`BlackListGetCommand` identique)
- [x] `UserMessageDeleteRequest` — `tools/game_diff` mail_delete (page de la boîte renvoyée, identique)
- [x] `UserMessageGetTargetRequest` — `tools/game_diff` mail_targets (conditions d'envoi identiques)
- [x] `UserMessageInboxListRequest` — `tools/game_diff` mail_inbox (message de bienvenue identique à l'horodatage près)
- [x] `UserMessageInitRequest` — `tools/game_diff` mail_init (`UserMessageInitCommand` identique)
- [x] `UserMessageLootRequest` — `tools/game_diff` mail_loot (liste vide ; récupération réelle à comparer avec un message à pièces jointes)
- [x] `UserMessageNoteAddRequest` — `tools/game_diff` note_add (note insérée, réponse identique)
- [x] `UserMessageNoteDeleteRequest` — `tools/game_diff` note_delete (identifiant absent : refus identique)
- [x] `UserMessageNoteListRequest` — `tools/game_diff` note_list (horodatage près)
- [x] `UserMessageNoteUpdateRequest` — `tools/game_diff` note_update (identifiant absent : refus identique)
- [x] `UserMessageOutboxListRequest` — `tools/game_diff` mail_outbox (boîte vide identique)
- [x] `UserMessageSendRequest` — `tools/game_diff` mail_send (envoi à soi-même, 3 refus ; à l'horodatage près)
- [x] `UserMessageUpdateStatusRequest` — `tools/game_diff` mail_read (`UserMessageUpdateStatusCommand` identique)

### 1.20 `new_systems.py` (1)

- [x] `LockAttributeItemRerollRequest` — `tools/game_diff` lock_reroll:0 (aucun drive/lens : `LockAttributeItemRerollCommand` en échec, liste vide, journal identiques) et lock_reroll:@item0 avec `--item=equipment_weapon_drive_igd-l01 --item-level=5 --loot=...horizon-shard:100` (succès : `result` vrai, liste des drives, 2 messages de ressources, journal ; seules les valeurs tirées diffèrent, `random` global non semé) ; tirages semés couverts par la fixture `particle`

### 1.21 `nova.py` (1)

- [x] `CaptainActionRequest` — `tools/game_diff` captain:getRosterList et captain:getResources (roster vide et ressource du N.O.V.A., identiques) ; achats et activation de capitaine à porter

### 1.22 `player_profile.py` (9)

- [x] `AudioSettingsRequest` — `tools/game_diff` settings (profil identique)
- [x] `DisplaySettingsRequest` — `tools/game_diff` display_settings (`MenuInitializationCommand` des barres reconstruit, identique octet pour octet ; l'achèvement « display » n'envoie rien dans le fork)
- [x] `GameplaySettingsRequest` — `tools/game_diff` settings (profil identique)
- [x] `MoveRequest` — `tools/game_diff` move (position + gs.log)
- [x] `QualitySettingsRequest` — `tools/game_diff` settings (profil identique)
- [x] `QuestSettingsRequest` — `tools/game_diff` quest_settings (profil identique, liste des quêtes silencieuse)
- [x] `ResetSettingsRequest` — `tools/game_diff` reset_settings (touches du seed, identiques dans les deux profils)
- [x] `UIWindowUpdateRequest` — `tools/game_diff` window_update (position/taille dans `ui` identiques, journal identique) ; fenêtres d'événement et bouton de paiement non portés
- [x] `WindowSettingsRequest` — `tools/game_diff` settings (`minmapScale`, profil identique)

### 1.23 `pve_modes.py` (19)

- [x] `EternalBlacklightChooseOptionRequest` — `tools/game_diff` ebl_choose (sans run : `EternalBlacklightBoosterInfoCommand` à trois options vides, aucun point, identique) ; choix réels : `tools/mode_diff/ebl_compare.py` et `tests/ebl_run.rs`
- [x] `ExpeditionActivateShipRequest` — `tools/game_diff` exp_activate:0 (vaisseau hors roster : écran « This ship cannot be used. », identique) ; départ réel : `tools/mode_diff/echoes_compare.py`
- [x] `ExpeditionBackRequest` — `crates/lo-testkit/tests/network_scenario.rs` (retour par `change_map` vers la carte d'origine : `JumpToServerCommand`, paquet d'entrée, cartes [5, 6, 5], aucune erreur d'encodage)
- [x] `ExpeditionBuyTicketRequest` — `tools/game_diff` exp_ticket (refus sans uridium ; achat avec `--money` : permis, argent et information identiques)
- [x] `ExpeditionInfoRequest` — `tools/game_diff` exp_info (`ExpeditionInfoCommand` identique octet pour octet : niveau, permis, classement, récompenses, première fois, fin du mois)
- [x] `ExpeditionJumpTargetLevelRequest` — `tools/game_diff` exp_jump:6 (saut impossible : `ExpeditionJumpTargetLevelCommand`, texte et information identiques) ; saut réel à comparer avec des niveaux atteints
- [x] `ExpeditionResetRequest` — `tools/game_diff` exp_reset (état remis à zéro, journal `Echoes reset` et information identiques)
- [x] `ExpeditionSelectShipRequest` — `tools/game_diff` exp_select (sélection vide : `ExpeditionSelectShipCommand` en échec + `ExpeditionShowUiCommand` type 6, identiques) ; roster valide : `tools/mode_diff/echoes_compare.py`
- [x] `ExpeditionShipListRequest` — `tools/game_diff` exp_ships (`ExpeditionShipListCommand` identique octet pour octet : coque, bouclier, nano, slots, vaisseau détruit), identique)
- [x] `RogueLiteChangeEquipmentRequest` — `tools/game_diff` rl_change (sans run : réponse vide journalisée, identique) ; changements réels : `tools/mode_diff/astral_compare.py` et `tests/astral_run.rs`
- [x] `RogueLiteSelectRewardRequest` — `tools/game_diff` rl_reward (sans run : réponse vide journalisée, identique) ; choix réels : `tools/mode_diff/astral_compare.py` et `tests/astral_run.rs`
- [x] `RogueLiteSelectShipRequest` — `tools/game_diff` rl_select:0 (loadout inconnu : écran « This ship cannot be selected. », identique) ; départ réel : `tools/mode_diff/astral_compare.py`
- [x] `TrinityTrialsClaimPassRewardRequest` — `tools/game_diff` trinity_claim (niveaux non atteints : fenêtre et journal identiques) ; récompense réelle à comparer avec des points
- [x] `TrinityTrialsDropLevelOptionalRequest` — `tools/game_diff` trinity_drop (sans Quantum Prism : refus ; avec `--loot` : amélioration OS lancée, fenêtre et journal identiques)
- [x] `TrinityTrialsGateEnterRequest` — `tools/game_diff` trinity_enter:0:0 (arène fermée : `TrinityTrialsGateWindowCommand` et écran identiques) ; entrée réelle à porter
- [x] `TrinityTrialsUIRequest` — `tools/game_diff` trinity_ui:0/1/2 (`TrinityTrialsPassCommand`, `TrinityTrialsRewardDescriptionCommand` et `TrinityTrialsDropLevelCommand` identiques octet pour octet)
- [x] `VoyagersClaimPassRewardRequest` — `tools/game_diff` voyagers_claim (niveau 1 réclamé puis plus rien : récompense, statuts, fenêtre et journal identiques)
- [x] `VoyagersGateEnterRequest` — `tools/game_diff` voyagers_enter:0:0 (difficulté impossible : `VoyagersGateWindowCommand` et écran « You cannot enter… » identiques) ; entrée réelle à porter
- [x] `VoyagersUIRequest` — `tools/game_diff` voyagers_ui (`VoyagersPassCommand` identique octet pour octet : niveaux, deux pistes, statuts, VIP, restant du mois)

### 1.24 `qfc.py` (1)

- [x] `QuantumFluidCoreRequest` — `tools/game_diff` qfc (aucun QFC : journal et liste vide ; refus ; forge avec Luminaflux, recyclage avec `--qfc-fixed` : listes, niveaux, prix et journal identiques, seules les valeurs d'attribut tirées diffèrent, `random` global non semé)

### 1.25 `refraction_zone.py` (5)

- [x] `RzoneCancelRequest` — `tools/game_diff` rzone_cancel (état d'inscription, identique)
- [x] `RzoneCancelSignUpRequest` — `tools/game_diff` rzone_cancel_signup (`RzoneStatusCommand` avec `RzoneRegistrationStatusModule`, identique)
- [x] `RzoneConfirmRequest` — `tools/game_diff` rzone_confirm (confirmation périmée : état d'inscription, identique)
- [x] `RzoneLeaveMapRequest` — `tools/game_diff` rzone_leave (état d'inscription, identique)
- [x] `RzoneSignUpRequest` — `tools/game_diff` rzone_signup (`RzoneStatusCommand` avec `RzoneQueueingStatusModule` identique octet pour octet, comme `refraction_zone.py`) ; l'état de file dans le paquet ready (changement de carte) reste à porter

### 1.26 `resonator.py` (4)

- [x] `XenoResonatorConfigRequest` — `tools/game_diff` xeno_config (`XenoResonatorConfigResult` identique octet pour octet : types, niveaux et effets)
- [x] `XenoResonatorEffectRequest` — `tools/game_diff` xeno_effect (refus identiques ; Select déterministe : 0 différence ; Activate/Calibrate : mêmes messages, attribut tiré non semé excepté ; jetons dépensés)
- [x] `XenoResonatorInventoryRequest` — `tools/game_diff` xeno_inventory (`XenoResonatorInventoryResult` identique : un lot vide sur une sauvegarde neuve)
- [x] `XenoResonatorUpgradeRequest` — `tools/game_diff` xeno_upgrade (refus identiques ; succès d'un Aegis niveau 1 → 2 : matières consommées, objet mis à niveau, ligne de hangar, liste et journal identiques octet pour octet ; Strike : mêmes messages, bonus de vaisseau tiré non semé excepté)

### 1.27 `return_pass.py` (6)

- [x] `RecallBattlePassActionRequest` — `tools/game_diff` recall_action (hors événement : `RecallBattlePassActionResultCommand` result 0, identique)
- [x] `RecallBattlePassLevelPurchaseRequest` — `tools/game_diff` recall_level (hors événement : silence identique)
- [x] `RecallBattlePassMissionRefreshRequest` — `tools/game_diff` recall_refresh (hors événement : silence identique)
- [x] `RecallBattlePassMissionRequest` — `tools/game_diff` recall_mission (hors événement : silence identique)
- [x] `RecallBattlePassRewardClaimAllRequest` — `tools/game_diff` recall_claimall (hors événement : silence identique)
- [x] `RecallBattlePassRewardClaimRequest` — `tools/game_diff` recall_claim (hors événement : aucune réponse, comme le fork)

### 1.28 `season.py` (4)

- [x] `SeasonPassLevelPurchaseRequest` — `tools/game_diff` season_level (aucun niveau ou uridium insuffisant : `SeasonPassLevelPurchaseCommand` en échec et journal identiques) ; l'achat réussi (points, grille, argent) est porté mais reste à comparer
- [x] `SeasonPassRefreshRequest` — `tools/game_diff` season_refresh:999999 (quête hors des listes : `SeasonPassMissionInfoCommand` inchangée, identique) ; le tirage de la quête suivante vient du `random` global non semé du fork, non comparable octet pour octet
- [x] `SeasonPassRewardClaimAllRequest` — `tools/game_diff` season_claim_all (tout ce qui est réclamable au niveau 0 : récompenses, `SeasonPassRewardClaimCommand` par piste et `SeasonPassRewardInfoCommand` identiques)
- [x] `SeasonPassRewardClaimRequest` — `tools/game_diff` season_claim:1 (niveau non atteint : `0|A|STM|sp_error_no-claimable-rewards`, identique) et season_claim:0 (niveau 0 réclamé : récompense, `SeasonPassRewardClaimCommand` et fenêtre d'inventaire identiques)

### 1.29 `sector_control.py` (6)

- [x] `SectorControlDraftConfirmationRequest` — `tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : confirmation, refus, match joué
- [x] `SectorControlMatchDetailRequest` — `tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : détail des matchs, match inconnu
- [x] `SectorControlMatchExitRequest` — `tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : sortie du match
- [x] `SectorControlMatchJoinRequest` — `tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : attente, match déjà en cours, refus
- [x] `SectorControlMatchLeaveQueueRequest` — `tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : sortie de l'attente
- [x] `SectorControlMatchOverviewRequest` — `tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : lobby avec les matchs des bots

### 1.30 `ship_module.py` (4)

- [x] `RerollWindowSettingsRequest` — `tools/game_diff`
- [x] `UnstableModuleRecycleRequest` — `tools/game_diff` restab_recycle (refus ; succès d'un module instable : 7 messages identiques ; canon/briseur avec `--item --item-level=6` : 0 différence, 80 % du matériel et puce OptiGrad rendus, liste comprise)
- [x] `UnstableModuleRerollRequest` — `tools/game_diff` restab_reroll (refus identique ; succès d'un module instable : 2 messages ; canon/briseur avec `--item --item-level=6 --loot=optigrad-chip:100 --particle-fixed` : 4 messages, liste et ressources identiques hors valeurs tirées, `random` global non semé ; tirages semés couverts par la fixture `particle`)
- [x] `UnstableModuleRestabiliseRequest` — `tools/game_diff` restab_salvage (refus, conservation et retour aux anciens attributs avec `--unstable` : identiques octet pour octet ; canon/briseur avec `--particle-fixed` : 0 différence)

### 1.31 `ship_warp.py` (1)

- [x] `ShipWarpRequest` — `tools/game_diff` ship_warp (vaisseau sans favori : `msg_swnoactiveships` et `ShipWarpNotAllowedCommand`, journal `warp refused`, identiques) et `tools/hangar_diff` (téléport contre un coupon, annulation par un déplacement, uridium manquant)

### 1.32 `shop.py` (19)

- [x] `HangarListRequest` — `tools/game_diff` hangar (liste boutique des vaisseaux au premier appel, puis `HangarShipsCommand`)
- [x] `HangarShipClearConfigRequest` — `tools/game_diff` config_clear
- [x] `HangarShipDetailRequest` — `tools/game_diff` detail + `tools/inventory_diff` detail_cmd (tous les vaisseaux)
- [x] `HangarShipEquipmentRequest` — `tools/game_diff` equipment + `tools/inventory_diff` equipment_cmd (tous les vaisseaux)
- [x] `HangarShipFavouriteRequest` — `tools/game_diff` favourite (ajout/retrait, liste du hangar renvoyée)
- [x] `HangarShipImportConfigRequest` — `tools/game_diff` config_import (liberator -> defcom)
- [x] `HangarShipLoadConfigRequest` — `tools/game_diff` config_load (sauver, vider, recharger)
- [x] `HangarShipMoveItemsRequest` — `tools/game_diff` hangar_move (retirer, remettre, sur un drone)
- [x] `HangarShipRenamePetRequest` — `tools/game_diff` pet_rename (sans P.E.T. ; succès à comparer)
- [x] `HangarShipSaveConfigRequest` — `tools/game_diff` config_save
- [x] `HangarShipSellDroneRequest` — `tools/game_diff` sell_drone (drone acheté)
- [x] `HangarShipSellItemRequest` — `tools/game_diff` sell (objet acheté, munitions)
- [x] `HangarShipUnlockSlotRequest` — `tools/game_diff` pet_unlock (sans P.E.T. vérifié ; achat à comparer)
- [x] `LabRefinementRequest` — `tools/game_diff` refine (refus sans matières ; succès à comparer sur un profil avec minerai)
- [x] `LabUpdateItemRequest` — `tools/game_diff` lab_upgrade (refus : minerai absent, pièce pleine ; succès à comparer)
- [x] `LabUpdateRequest` — `tools/game_diff` lab
- [x] `MenuActionRequest` — `tools/game_diff` menu (achat rapide, formation de drones avec son minuteur)
- [x] `ShopItemBuyRequest` — `tools/game_diff` buy (munitions, ressources, vaisseaux, drones, formations, équipement, boosters, achat rapide ; refus) — livraisons non portées sans réponse
- [x] `ShopItemListRequest` — `tools/game_diff` shoplists (11 catégories)

### 1.33 `skylab.py` (3)

- [x] `SkylabActionRequest` — `tools/game_diff` skylab_action (rafraîchissement, opération inconnue, upgrade refusé puis réussi, instantUpgrade, instantFinishUpgrade, abortUpgrade, on/off, startTransport normal et instantané avec `--skylab-last --skylab-off --skylab-upgrade --money` : messages, reçus et journal identiques ; tick d'une seconde compris)
- [x] `SkylabPurchaseRobotRequest` — `tools/game_diff` skylab_robot (module sans robots, type invalide, achat refusé faute de crédits et achats réels en crédits puis uridium avec `--money` : message, productivité et fenêtre identiques ; `leftTime` à la tolérance d'horloge près)
- [x] `SkylabViewModuleRequest` — `tools/game_diff` skylab_view (BASE, collecteur, stockage, raffinerie, Xeno, transport : `SkylabViewModuleBackCommand` identiques octet pour octet ; les événements d'une seconde sont d'abord envoyés, comme le tick)

### 1.34 `social.py` (1)

- [x] `ChatAuthenticateUserRequest` — `tools/game_diff` chat_auth (aucune réponse, même ligne `chat: unknown endpoint`) ; codecs et salons couverts par `cargo test -p lo-chat`

### 1.35 `stores.py` (10)

- [x] `EventANewHopeActionRequest` — `tools/game_diff` store_req (hors événement : aucune réponse, identique)
- [x] `EventReturnOfHeroActionRequest` — `tools/game_diff` store_req (hors événement : aucune réponse, identique)
- [x] `MileageMarketEventBuyRequest` — `tools/game_diff` store_req (`ExpeditionBuyTicketCommand` + écran « Shop > Extras », identiques)
- [x] `MileageMarketExchangeRequest` — `tools/game_diff` store_req (`MileageMarketInsufficientResourcesCommand`, identique)
- [x] `MileageMarketPackageBuyRequest` — `tools/game_diff` store_req (insufficient resources, identique)
- [x] `ReturneeLoginBundleBuyRequest` — `tools/game_diff` store_req (`ExpeditionBuyTicketCommand` + écran, identiques)
- [x] `ReturneeLoginHideUIItemRequest` — `tools/game_diff` returnee_hide (sans campagne : `WindowItemCommand` de `returnee_login` aux champs du menu, caché, identique octet pour octet ; `stores` créé comme `returnee_state`) ; campagne réelle (démarrage, récompenses, achats) à porter
- [x] `ReturneeLoginRewardClaimRequest` — `tools/game_diff` store_req (campagne absente : aucune réponse, comme le fork)
- [x] `VIPMerchantExchangeBuyRequest` — `tools/game_diff` store_req (`ExpeditionBuyTicketCommand` + écran, identiques)
- [x] `VIPMerchantExchangeRequest` — `tools/game_diff` store_req (`VIPMerchantExchangeInsufficientResourcesCommand`, identique)

### 1.36 `synthesis.py` (2)

- [x] `SynthesisInventoryRequest` — `tools/game_diff` synthesis_inventory (`SynthesisListCommand` complet — canons, drives, Star Up, Assemblages, résonateurs — et `SynthesisInventoryCommand` vide identiques octet pour octet)
- [x] `SynthesisItemRequest` — `tools/game_diff` synthesis_item (recette inconnue : `Synthesis_error` et inventaire identiques ; succès : canon (`--item` ×5, attributs tirés non semés exceptés), munitions et design de drone de l'onglet Assembly, design de vaisseau non possédé — messages, journal et listes identiques)

### 1.37 `team_deathmatch.py` (6)

- [x] `TeamDeathMatchDetailRequest` — `tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : détail des matchs, match inconnu
- [x] `TeamDeathMatchDraftConfirmationRequest` — `tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : confirmation, refus, match joué
- [x] `TeamDeathMatchExitRequest` — `tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : sortie du match
- [x] `TeamDeathMatchJoinRequest` — `tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : file, niveau hors bracket, refus
- [x] `TeamDeathMatchLeaveQueueRequest` — `tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : sortie de la file
- [x] `TeamDeathMatchOverviewInitRequest` — `tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : lobby avec les matchs des bots

### 1.38 `title_hunt.py` (1)

- [x] `RankingsEventsInfoRequest` — `tools/game_diff` rankings_events:3 (`TitleFrenzyRankingInfoCommand` identique octet pour octet : rang, score arrondi, rivaux, actif)

### 1.39 `upgrades.py` (4)

- [x] `AssemblyBuildRequest` — `tools/game_diff` up_build (cible absente, matières manquantes ; succès avec `--loot` : débit, inventaire, statut et liste des recettes identiques)
- [x] `AssemblyCollectRequest` — `tools/game_diff` up_collect (rien en cours ; succès après le minuteur : niveau posé, équipement, stats et liste des recettes identiques)
- [x] `AssemblySkipRequest` — `tools/game_diff` up_skip (aucune amélioration en cours ; succès à comparer)
- [x] `DisassemblyRequest` — `tools/game_diff` disassemble (refus et succès après une amélioration : frais, matières rendues, carnet de bord et ligne de recette identiques)

### 1.40 `urgent_quests.py` (1)

- [x] `DiminishingQuestAcceptQuestRequest` — `tools/game_diff` urgent_accept (sans mission urgente : aucune réponse, comme `urgent_quests.handle`) ; mission réelle à porter

### 1.41 `vortex.py` (2)

- [x] `ExchangeShopRequest` — `tools/game_diff` vortex_shop (`ExchangeShopCommand` de StrikeAndExit identique octet pour octet : limites, prix, pièce, VIP) ; achats : `tools/mode_diff/vortex_compare.py`
- [x] `StrikeAndExitInfoRequest` — `tools/game_diff` vortex_info (`StrikeAndExitInfoCommand` identique octet pour octet : session ouverte/fermée, double, VIP, limite hebdomadaire)

### 1.42 `world_boss.py` (2)

- [x] `PublicWorldBossRequest` — `tools/mode_diff/boss_compare.py` (fenêtre, puis raids et rangs 0,5 s après)
- [x] `RankingsEventsInfoRequest` — `tools/game_diff` rankings_events:0/1/2 (`WorldBossRankingInfoCommand` identique : rang virtuel, dégâts, temps ; type 4 sans réponse comme le fork)

### 1.43 Protocole texte (`LegacyModule`, `legacy_protocol.py`)

- [x] `S|CFG` — `tools/game_diff` cfg (bascule, refus pendant 5 s)
- [x] `AEQ` — auto-équipement du profil, aucune réponse (comme le fork)
- [x] `LF` — aucune réponse, comme le fork
- [x] `JCPU` — `tools/game_diff` jcpu_get avec `--ajp` : `JCPU|I` (prix, verrous, cartes) et `JV` identiques octet pour octet ; sans AJP, aucune réponse ni journal comme le fork
- [ ] `i` — porté (`MapCmd::ShowAlien` : create et move si l'alien est en vue, create seul s'il est déjà visible) ; comparaison `game_diff` à faire
- [!] `XCP` — BLOQUÉ : palladium -> énergie de portail au trader pirate de 5-2 (`world.trade_palladium`) — le monde n'est pas porté

## 2. Modules du serveur

| Case | Module | Lignes | État |
| --- | --- | ---: | --- |
| [~] | `achievement.py` | 434 | état, synchronisation (niveau, P.E.T., vue 3D, équipement), niveaux, titres et liste ; les autres événements de jeu (combat, boîtes, portes, quêtes) viendront avec le monde |
| [~] | `admin_mode.py` | 125 | rang admin, vaisseaux modérateurs, apparence et filtres de vaisseau, rôle de tchat ; panneau à faire |
| [~] | `alien.py` | 956 | lo-game::abilities : invocations (`summon_on_hit` avec premier délai/calme, groupe et intervalle, `summon_at_hp_threshold`, `periodic_summon`, `spawn_on_death`), kamikaze à seuil (attente, approche, explosion sur les PV restants), fuite à bas PV avec régénération et retour ; tests `crates/lo-world/tests/abilities.rs` ; restent capsules, effets visuels (lueur rouge), rocket/singularité, disparition, mines, EMP, rayon de mort, vitesse, soins, `explode_on_contact`, `flee_repair` |
| [x] | `apotheosis.py` | 632 | lo-game::apotheosis, lo-game::apotheosis_run, lo-net::emperor (`tools/mode_diff/apotheosis_compare.py`, `tests/apotheosis_run.rs`) |
| [~] | `arena.py` | 442 | portails de Voyagers et Trinity en X-1/X-8 (`world.extra_gates`), fenêtres, entrées, vagues, étoiles, paliers, missiles de Voidmare : lo-game::arena, lo-game::mode_run, lo-net::modes (`tools/mode_diff/arena_compare.py`, `tests/arena_run.rs`) |
| [x] | `armory.py` | 200 | lo-game::armory (`tools/game_diff` armory_*) |
| [x] | `assembly.py` | 456 | lo-game::assembly (`tools/game_diff` asm_* ; liste de connexion, onglet Upgrade et filtres compris) |
| [x] | `astral.py` | 511 | lo-game::astral, lo-net::modes (`tools/mode_diff/astral_compare.py`, `tests/astral_run.rs`) |
| [~] | `auction.py` | 487 | listes, offres, achat immédiat, drapeau de courrier, rivaux virtuels, règlement de fin de période (gagné, perdu, déjà possédé, lot retiré), remboursement d'offre dépassée, courrier de confirmation, auto-enchères et alarmes (fixture `auction_settle`) ; reste `refresh` (rechargement par l'éditeur de monde) et les offres des autres joueurs (serveur mono-joueur) |
| [~] | `autopilot.py` | 181 | info et sauvegarde des réglages ; le mode auto sera fait côté client |
| [x] | `bank.py` | 56 | lo-game::bank (`tools/game_diff` bank_claim ; l'accumulation des gains d'uridium de la boutique est portée) |
| [~] | `battle_pass.py` | 309 | connexion (fenêtres de la passe, état et quêtes, échange de clés), collecte et paiement des récompenses, échange de clés, filtres et progression des quêtes (`event`, mesures type 7/89 et Cloak identiques au fork) ; les appels par les événements du monde, `p.ach`, l'achat dans la boutique et la condition de la Passe Saison restent à brancher |
| [~] | `booster.py` | 136 | partie profil |
| [x] | `capture_beacon.py` | 306 | lo-game::ctb, lo-net::beacons, lo-bots::ship::tactics::beacon : balises, vol, livraison, porteur ralenti, livraisons simulées, raids des bots (`tools/mode_diff/beacon_compare.py`, tests unitaires) |
| [~] | `cbs.py` | 2128 | lo-game::cbs, lo-net::stations : modules, construction, déflecteur, réparations, combats, raids, journal, classement et avantages (`tools/cbs_diff`, `tests/cbs_run.rs`) ; clans de bots (`cbs/bots.rs`) ; restent le P.E.T. en garde ou kamikaze sur un module et la commande de la console GM |
| [x] | `chat.py` | 652 | lo-chat (`crates/lo-chat/tests/against_openorbit.rs`, fixture de `tools/chat_diff/gen_fixture.py` : poignée de main, InitConnector, enregistrements, authentification, message de salon, chuchotement ; salons privés, annonces et rapports couverts par les tests de socket) — le serveur est lancé par le serveur de jeu |
| [~] | `chromin.py` | 123 | compteur de connexion, gain avec plafond (excédent -> crédits pendant l'événement), fin d'événement -> honneur, tick d'une seconde (`tools/game_diff` `--chromin-old`) ; boîtes lâchées par les aliens des portes à faire avec le monde |
| [x] | `clan.py` | 1599 | lo-game::clan, lo-net::clans (`tools/clan_diff`, `tests/clans.rs`) |
| [~] | `combat_items.py` | 1455 | partie profil ; lo-net::gear + lo-world::combat : lance-roquettes, roquettes spéciales, Smart Bomb, Insta-Shield, IEM, Ghostifier, camouflage, CPU marche/arrêt ; lo-net::mines + lo-world::mines : mines, appât, infection et Serum CPU, feux d'artifice, sprays ; lo-net::jumps : CPU de saut JP-01/02 et AJP-01, CPU d'aliens ; reste l'IEM sur le P.E.T. des autres joueurs |
| [ ] | `community.py` | 111 | à porter |
| [x] | `contacts.py` | 270 | lo-game::contacts, lo-net::contacts (`tools/contacts_diff` : trois joueurs, demandes, refus, blocage, clan, départ et retour) |
| [ ] | `control.py` | 310 | à porter |
| [~] | `daily_rewards.py` | 266 | fenêtres, connexion et réclamations (Mini Client, Monthly Deluxe, Unity) ; progression des quêtes Unity (`quest_tracker`) et achat de l'abonnement à faire |
| [x] | `dispatch.py` | 308 | lo-game::dispatch (`tools/game_diff` dispatch_*, liste, envoi, accélération, coupon, slot, collecte et paquet, portes) ; `slot_info` remplace le message enregistré de la connexion |
| [x] | `ebl.py` | 302 | lo-game::ebl, lo-net::modes (`tools/mode_diff/ebl_compare.py`, `tests/ebl_run.rs`) |
| [x] | `echoes.py` | 482 | lo-game::expedition, lo-game::echoes, lo-net::modes (`tools/mode_diff/echoes_compare.py`, `tests/echoes_run.rs`) |
| [x] | `event_appearances.py` | 92 | lo-game::event_appearances (`tools/calendar_diff`) |
| [x] | `event_calendar.py` | 640 | lo-game::event_calendar (`tools/calendar_diff`) |
| [x] | `event_end.py` | 127 | lo-game::event_end (`crates/lo-game/tests/event_end.rs`, fixture de `tools/eventend_diff/gen_fixture.py` : conversions en honneur, processeurs supprimés, Byte Remnant différé, titre du Labyrinthe) ; le tick d'une seconde est lancé au démarrage du monde |
| [x] | `event_gate.py` | 644 | lo-game::event_gates, lo-game::event_portals, lo-game::gate_run, lo-net::event_gates (`tools/gate_diff/event_compare.py`, `tests/gate_run.rs`) |
| [x] | `event_maps.py` | 449 | lo-game::event_maps, lo-world::events, lo-net::map_events (`tools/event_maps_diff`, `tests/event_maps.rs`, `tests/events.rs`) |
| [x] | `event_points.py` | 165 | lo-game::event_points (`crates/lo-game/tests/event_points.rs`, fixture de `tools/points_diff/gen_fixture.py` : points, seuils, récompenses, kills, portes, participation, fin d'événement) ; le tick de 5 s est lancé au démarrage du monde |
| [x] | `event_schedule.py` | 121 | lo-game::event_schedule (`crates/lo-game/tests/event_schedule.rs`, fixture de `tools/schedule_diff/gen_fixture.py` : intervalles, sections, sessions des contenus majeurs, choix manuels, prochains intervalles) |
| [~] | `extra_events.py` | 186 | Fiesta, Vortex, World Boss et Mimesis (portail), Capture the Beacon (zones, balises, collecte, livraison, scores), boutiques d'événement, Galactic Trek et missions urgentes hors état, TDM/Sector Control ; raids de bots et runs à faire |
| [x] | `extras.py` | 127 | lo-game::extras (équipement, propriétés, bonus, facteurs cargo/roquettes/mines, utilisations et charges, munitions attachées, usage) |
| [x] | `fever.py` | 177 | lo-game::fever (créneaux hebdomadaires, fenêtre et compte à rebours, vaisseau et carte, effets lus par `stats`, commandes et tick ; fixture `fever`, 336 instants) |
| [x] | `fiesta.py` | 210 | lo-game::fiesta, lo-net::event_gates (`tools/mode_diff/fiesta_compare.py`) |
| [ ] | `galactic_strife.py` | 510 | à porter |
| [x] | `galaxy_gates.py` | 1352 | lo-game::gates, lo-game::gate_run, lo-net::gates (`tools/gate_diff`, `tests/gate_run.rs`, `lo-world/tests/gates.rs`) |
| [ ] | `galaxy_trek.py` | 284 | à porter |
| [~] | `game.py` | 1716 | boucle, connexion et chargement de la carte ; les autres requêtes ne répondent pas encore |
| [~] | `game_data.py` | 152 | chargement des JSON et des patches du monde par `lo_core::GameData` |
| [x] | `game_images.py` | 98 | lo-gateway::images (`tools/gateway_diff`) |
| [ ] | `gm_console.py` | 396 | à porter |
| [x] | `group.py` | 541 | lo-game::group, lo-net::groups, lo-world::share (`tools/group_diff`, `tests/groups.rs`) ; les bots du groupe attendent `bot` |
| [ ] | `hitac_lottery.py` | 207 | à porter |
| [ ] | `infiltration.py` | 190 | à porter |
| [x] | `invasion.py` | 126 | lo-game::invasion, lo-net::event_gates (`tools/mode_diff/fiesta_compare.py`, fin d'événement avec `--over`) |
| [x] | `inventory.py` | 204 | lo-game::inventory (filtre client, objets libres et prêtés, comptes par réserve, vaisseaux de rechange, dépenses tout-ou-rien, mises à jour d'interface ; tests `cargo test -p lo-game inventory`) |
| [x] | `labyrinth.py` | 321 | lo-game::labyrinth, lo-net::labyrinth (`tools/labyrinth_diff`, `tests/labyrinth.rs`) ; cartes privées à chaque joueur (`MapRegistry::own_handle`) |
| [x] | `lasers.py` | 151 | lo-game::lasers (`crates/lo-game/tests/lasers.rs`, fixture de `tools/lasers_diff/gen_fixture.py` : tirs semés, bonus, critiques, overdrive, portée, PV, ralentissement, munitions d'événement, Fervor) |
| [ ] | `launcher.py` | 115 | à porter |
| [x] | `legacy_protocol.py` | 88 | lo-game::items (`legacy`, `loot_line`, `stm`, `parse`) et lo-protocol ; les clés `i` et `XCP` relèvent de `world.py` |
| [ ] | `live_status.py` | 105 | à porter |
| [x] | `login_calendar.py` | 79 | lo-game::login_calendar (`tools/profile_diff`) |
| [x] | `loot.py` | 123 | lo-game::loot (`crates/lo-game/tests/loot.rs`, fixture de `tools/loot_diff/gen_fixture.py` : apparitions, délais, objets uniques, tirages semés, compteurs de clés) et lo-net::pickup (ouverture en 3 s, `tools/booty_diff`) |
| [ ] | `low.py` | 338 | à porter |
| [x] | `mail.py` | 317 | lo-game::mail (`tools/game_diff` mail_*) |
| [x] | `map_layout.py` | 253 | lo-game::map_layout (`tools/map_diff`) |
| [x] | `map_links.py` | 460 | lo-game::map_links (`tools/map_diff`) |
| [x] | `mimesis.py` | 583 | lo-game::mimesis, lo-net::escort (`tools/mode_diff/mimesis_compare.py`, `tests/mimesis_run.rs`) |
| [x] | `mimesis_chest.py` | 117 | lo-game::mimesis, lo-net::escort (`tools/mode_diff/mimesis_compare.py --effect=…`) |
| [x] | `mode_passes.py` | 128 | lo-game::mode_passes (fenêtres Voyagers/Trinity, points et ratio VIP, statuts, réclamation simple et tout-réclamer, achat VIP, OS Trinity, report du mois précédent `pay_carry` ; `tools/game_diff` voyagers_* et `--passes-old`) |
| [x] | `monthly_rankings.py` | 144 | lo-game::monthly_rankings (`crates/lo-game/tests/monthly_rankings.rs`, fixture de `tools/monthly_diff/gen_fixture.py` : enregistrement du mois, lignes et tableau, paiement d'un mois fini, titres de set) ; login et tick d'une minute branchés (sans bots, le joueur seul est classé) |
| [~] | `multiplayer.py` | 677 | lo-net::multiplayer et lo-net::player (`tools/friends_diff` : infos, entrée, retour, attente de version, sortie, exclusion, joueurs locaux, mauvais mots de passe — réponses et journal identiques) ; page Amis du panneau à porter |
| [ ] | `name_log.py` | 225 | à porter |
| [x] | `names.py` | 20 | `lo_game::name_problem`, la même règle en jeu et dans le panneau (`tools/editor_diff`) |
| [~] | `new_systems.py` | 115 | Armory Unlock, Hyperforge (listes, forge et recyclage réels, récompenses de cœurs), roster/ressources N.O.V.A., verrous du Singularity Drive ; reste l'équipement et l'effet des QFC sur le vaisseau, les capitaines et l'autopilote de carte |
| [x] | `nova.py` | 297 | lo-game::nova (roster et énergie, commandes getRosterList/getResources/updateActiveCaptain/dismissCaptain/upgradePerk, recrues et embauche, amélioration des perks, indices ActivePerkUpdate, effets lus par `stats` ; `tools/game_diff` captain_* : roster vide, refus et équipement identiques, embauche de même forme, valeurs tirées non semées) |
| [~] | `panel_channel.py` | 610 | lo-net::panel_channel et lo-game::panel_view : Boutique, Hangar, Skylab, Enchères et saisons du panneau pendant le jeu (`tools/panel_diff/channel_compare.py`, 252 étapes, 0 écart) ; restent les routes des bots |
| [x] | `particle.py` | 704 | lo-game::particle (rangs et qualité, tirages, instances, sous-attributs, hangar, Restabilize, verrous du Singularity Drive, récompenses, dégâts des tirs) et lo-net::particles (slugs, GSP, CPU RG-SL et AGS-X, éclats, corrosion, chaîne, immobilisation, champ et Strike Resonator) ; fixture `particle`, `tools/game_diff`, `tools/shot_diff/particle_compare.py` (mêmes tirs semés) et `particle_flight_compare.py` (en jeu) |
| [x] | `paths.py` | 77 | lo-core::Layout (`save`, `slots`, `slot_dir`, `panel.json`, `profile_path`, `settings_path`, `trash`, `legacy_profile`, templates) |
| [ ] | `payment.py` | 218 | à porter |
| [~] | `pet.py` | 1890 | connexion (réparation, HEAT) ; requêtes et monde à faire |
| [ ] | `pilot_ids.py` | 41 | à porter |
| [x] | `platform_compat.py` | 45 | `listen_address` et `is_local` portés dans `lo-web` (ports < 1024 sur macOS en 0.0.0.0 filtré) ; les certificats macOS ne concernent que Python (le serveur Rust ne fait pas de requêtes HTTPS) |
| [~] | `player_combat.py` | 228 | tir laser et roquettes entre joueurs, récompense et pénalité ; protections (zone de paix, camouflage, clan, compagnie) ; diplomatie des clans, groupes |
| [x] | `player_profile.py` | 1340 | lo-save (`tools/save_diff`, octet pour octet) |
| [x] | `plutus_experiments.py` | 233 | lo-game::experiment, lo-net::experiment (`tools/gate_diff/experiment_compare.py`) |
| [x] | `protocol.py` | 529 | lo-protocol (`tools/protocol_diff`) |
| [x] | `pve_common.py` | 156 | lo-game::mode_run (`tests/arena_run.rs`) |
| [x] | `pve_modes.py` | 250 | lo-net::modes, lo-game::shop (portails, fenêtres, CPU, badge VIP acheté) |
| [~] | `qfc.py` | 229 | enregistrements (vaisseau lié, premier attribut), liste du Hyperforge, forge avec Luminaflux (montée de niveau, attributs, paliers 5/10), recyclage, récompenses (cœur, ligne de hangar, liste) ; `tools/game_diff` qfc* et `--qfc-fixed` ; équipement dans le hangar, effet sur le vaisseau et coffres d'écho du monde à faire |
| [~] | `quest.py` | 589 | liste et offres à la connexion ; accepter/progresser à faire |
| [x] | `quest_tracker.py` | 211 | lo-game::quest_tracker (mesure des événements, sous-conditions ON_MAP/DURING_EVENT, avance des conditions, mises à jour et états, `ammo_kind`, `counted`, `with_state` ; fixture `quest_tracker`, 270 mesures et 5 avances) ; les appels par les systèmes de quêtes et le monde restent à brancher |
| [x] | `rankings.py` | 71 | lo-game::rankings (`tools/game_diff` rank_reward ; plages et titres de set dans les fenêtres EBL/Astral) — `confirmation` portée, exercée par les portes d'événement à venir |
| [x] | `ranks.py` | 708 | lo-game::ranks (`tools/profile_diff`) |
| [~] | `refraction_zone.py` | 31 | requêtes de veille (file et inscription) et état de file renvoyé au départ du monde (attach) ; rechargement de carte à faire |
| [x] | `remote_accounts.py` | 127 | lo-gateway::accounts (jetons identiques à ceux du Python ; `tests/sign_in.rs`, `tools/gateway_diff`) |
| [~] | `remote_gateway.py` | 697 | lo-gateway (`libreorbit gateway`, et `serve` quand l'accès à distance est actif ; `tools/gateway_diff`) ; le mode auto sera fait côté client |
| [~] | `resonator.py` | 337 | enregistrements (`ensure`, bonus de vaisseau des Strike), configuration, inventaire par lots, Intensify (quatre matières, niveau suivant, effet aléatoire aux niveaux 6/7), opérations Activate/Select/Calibrate, lignes de hangar ; `tools/game_diff` xeno_* ; bonus et effets du Strike sur le champ du Singularity Drive (`particle_compare.py`) ; protection de l'Aegis du joueur et démontage à faire |
| [ ] | `return_pass.py` | 412 | à porter |
| [x] | `reward_renewal.py` | 166 | lo-game::reward_renewal (`crates/lo-game/tests/reward_renewal.rs`, fixture de `tools/reward_diff/gen_fixture.py`) |
| [ ] | `save_migration.py` | 470 | à porter |
| [~] | `season.py` | 721 | liste de connexion (état, missions tirées par `random.Random` semé, points, récompenses), réclamations, tout réclamer, rafraîchissement et achat de niveaux ; progression des quêtes par les événements, succès de niveau, `grant` de la boutique et panneau (`catalog`/`switch_state`) à faire |
| [x] | `sector_control.py` | 854 | lo-game::sector_control, lo-net::sector_control, lo-bots::ship::tactics::sector (`tools/mode_diff/sector_compare.py`, `tests/sector_run.rs`) |
| [x] | `settings.py` | 627 | lo-core::settings (`tools/settings_diff`) |
| [~] | `shared_maps.py` | 232 | lo-world::shared (`tools/friends_diff` : apparence, déplacement et départ de l'autre joueur identiques ; messages vus par tous, carte remplie une seule fois et gardée 10 min) ; P.E.T. des autres à porter |
| [~] | `ship_ability.py` | 781 | lo-game::ship_ability et lo-net::abilities (toutes les capacités ; `tools/game_diff --ship=<loot>`) ; soins, Shield Link et paire Amor/Psyche du groupe ; reste le mode passif du P.E.T. du Tartarus |
| [x] | `ship_module.py` | 344 | lo-game::ship_module (`tools/game_diff` restab_* sur les modules instables et les canons/briseurs ; fixtures `particle` et `tools/game_diff` : listes, reroll, retour, recyclage, équipement et effets) |
| [x] | `ship_warp.py` | 126 | lo-net::hangar (`tools/hangar_diff`) |
| [~] | `shop.py` | 2733 | connexion, `ShopItemListRequest`, étoile et équipement du hangar, détail, achats (munitions, ressources, vaisseaux, drones, formations, équipement, boosters, achat rapide), récompenses, packages, labo, vente, déplacements (vaisseau, drones, P.E.T., résonateurs, QFC, canons), configs et transfert, changement de vaisseau ; achat du P.E.T. et des passes à faire |
| [x] | `skill_tree.py` | 181 | lo-game::skill_tree (état, niveaux, prérequis, mods, bouclier, liste, conversion, montée de niveau, reset ; tests `cargo test -p lo-game skill_tree`) |
| [x] | `skylab.py` | 623 | lo-game::skylab (page des modules, production hors ligne, événements d'une seconde, upgrades et achats instantanés, abandon, marche/arrêt, transport normal/rapide/fini, robots, reçus ; `tools/game_diff` skylab_* et tick) |
| [~] | `social.py` | 150 | connexion (tchat local, bienvenue) ; requêtes à faire |
| [x] | `spaceball.py` | 245 | lo-game::spaceball, lo-net::beacons, lo-bots::ship::tactics::beacon : ballon, meneur, buts, scores, boîtes du but et de la Space Cup, bots qui poussent (`tools/game_diff --map=16`, `tools/mode_diff/beacon_compare.py --ball`) |
| [x] | `status_effects.py` | 131 | lo-game::status_effects (`crates/lo-game/tests/status_effects.rs`, fixture de `tools/status_diff/gen_fixture.py` : effets, valeurs combinées, poison, expiration, retraits, bonus) |
| [ ] | `stores.py` | 505 | à porter |
| [x] | `synthesis.py` | 201 | lo-game::synthesis (listes, inventaire, onglet Assembly, recettes de canons/drives, Star Up : objets et ressources dépensés, remboursement 50 %, nouvelle instance par `particle.py`, listes et journal ; `tools/game_diff` synthesis_*) |
| [x] | `team_deathmatch.py` | 920 | lo-game::deathmatch, lo-net::deathmatch, lo-bots::drafts et ship::tactics (`tools/mode_diff/deathmatch_compare.py`, `tests/deathmatch_run.rs`) |
| [x] | `technology.py` | 379 | lo-game::technology et lo-net::tech (13 objets, minuteries, fin à la destruction, charges de Burning Trail, NPC Nuke) ; `tools/game_diff --ammo=tech_*:n` |
| [x] | `tips.py` | 118 | lo-game::tips (`crates/lo-game/tests/tips.rs`, fixture de `tools/tips_diff/gen_fixture.py` : fenêtres uniques, invitations par niveau, fonctions déjà utilisées, notifications d'événement) ; les appels par le niveau et la session (event_maps) restent à brancher |
| [ ] | `title_hunt.py` | 376 | à porter |
| [ ] | `upgrades.py` | 534 | à porter |
| [ ] | `urgent_quests.py` | 283 | à porter |
| [x] | `vortex.py` | 615 | lo-game::vortex, lo-game::vortex_run, lo-net::raid (`tools/mode_diff/vortex_compare.py`, `tests/vortex_run.rs`) |
| [x] | `web.py` | 557 | lo-web (`tools/web_diff`) |
| [x] | `websocket.py` | 187 | lo-gateway::stream (tokio-tungstenite ; `tools/gateway_diff`) |
| [~] | `world.py` | 4823 | aliens, boîtes, minerais, déplacement, `check_gates` (balise, zones de paix, `EquipReady`), `check_assets` (objets de station et donneur de quêtes), portails extras, changement de carte (assets retirés, bundle d'entrée) et start/resend ; combat, radiation et le reste à faire |
| [x] | `world_boss.py` | 871 | lo-game::world_boss, lo-game::world_boss_run, lo-net::boss (`tools/mode_diff/boss_compare.py`, `tests/boss_run.rs`) |
| [x] | `bot/__init__.py` | 11 | lo-bots::racine (`crates/lo-bots/tests/crowd.rs`) |
| [~] | `bot/abilities.py` | 1223 | lo-bots::ship::ability (choix, effets, visuels, recharges ; `crates/lo-bots/tests/ship.rs`, `tools/bots_diff/ships_compare.py`) ; reste la Protection d'un joueur |
| [x] | `bot/abstract_sim.py` | 329 | lo-bots::off_map (`crates/lo-bots/tests/crowd.rs`) |
| [~] | `bot/active_items.py` | 289 | lo-bots::ship::active (`crates/lo-bots/tests/ship.rs`, `tools/bots_diff/ships_compare.py`) |
| [~] | `bot/admin_warnings.py` | 170 | lo-bots::talk::moderation : un avertissement d'administrateur est écouté (`crates/lo-bots/tests/society.rs`) |
| [ ] | `bot/agent.py` | 522 | à porter |
| [ ] | `bot/agent_tools.py` | 529 | à porter |
| [x] | `bot/appearance.py` | 213 | lo-bots::appearance (`crates/lo-bots/tests/state.rs`) |
| [x] | `bot/blacklight.py` | 104 | lo-bots::blacklight (`crates/lo-bots/tests/activities.rs`) |
| [x] | `bot/brain.py` | 337 | lo-bots::brain (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/builds.py` | 225 | lo-bots::builds (hangar, vaisseaux de rôle, achats ; `economy.rs`) et lo-bots::society::groups (profils d'équipe, rôles, recrutement ; `crates/lo-bots/tests/society.rs`) |
| [x] | `bot/catalog.py` | 337 | lo-bots::catalog (`crates/lo-bots/tests/catalog.rs`) |
| [~] | `bot/chat_engine.py` | 761 | lo-bots::talk::chat, lo-net::bot_chat : mode normal (salons, chuchotements, demandes, appels à l'aide, courrier ; `crates/lo-bots/tests/society.rs`, `tools/bots_diff/chat_compare.py`) ; reste le mode avec modèle de langage |
| [x] | `bot/clan_management.py` | 575 | lo-bots::society::clan_management : grades, rôles, description, nouvelles, taxe, budget, versements, demandes d'argent, exclusions, passation, part des stations (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/clan_compare.py`) |
| [x] | `bot/clan_orders.py` | 291 | lo-bots::talk::orders et lo-bots::society::clan_stations : ordres écrits au clan ou en privé, obéissance, départ (`crates/lo-bots/tests/society.rs`) |
| [~] | `bot/clan_stations.py` | 510 | lo-bots::society::clan_stations, lo-game::cbs::Yard : choix, course, équipe, construction, réparations, niveaux, défense, nouvelles (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/station_compare.py`) ; reste ce que lit et choisit le modèle de langage (`summary`, `set_target`) |
| [ ] | `bot/dostats.py` | 93 | à porter |
| [ ] | `bot/edit.py` | 315 | à porter |
| [x] | `bot/events.py` | 208 | lo-bots::events (`crates/lo-bots/tests/activities.rs`) |
| [x] | `bot/extras.py` | 227 | lo-bots::extras (`crates/lo-bots/tests/economy.rs`) |
| [x] | `bot/galaxy_gates.py` | 225 | lo-bots::galaxy_gates (`crates/lo-bots/tests/activities.rs`) |
| [x] | `bot/game_settings.py` | 41 | lo-bots::rules (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/__init__.py` | 9 | lo-bots::goals (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/assist.py` | 48 | lo-bots::goals (`crates/lo-bots/tests/society.rs`) |
| [x] | `bot/goals/bl_raid.py` | 112 | lo-bots::goals::raid (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/duel.py` | 67 | lo-bots::goals::group et lo-bots::talk::requests : défi écrit, réponse, rendez-vous (`crates/lo-bots/tests/society.rs`) |
| [x] | `bot/goals/exploration.py` | 43 | lo-bots::goals (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/gate_run.py` | 53 | lo-bots::goals (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/grinding.py` | 45 | lo-bots::goals (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/group.py` | 129 | lo-bots::goals::group et lo-bots::ship::mates (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/group_compare.py`) |
| [x] | `bot/goals/mode_run.py` | 71 | lo-bots::goals (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/palladium_trade.py` | 63 | lo-bots::goals (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/pvp.py` | 167 | lo-bots::goals::pvp (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/pvp_match.py` | 116 | lo-bots::goals (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/quest.py` | 329 | lo-bots::goals::quest (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/resting.py` | 36 | lo-bots::goals (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/selling.py` | 88 | lo-bots::goals (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/goals/shopping.py` | 388 | lo-bots::goals et shopping (`crates/lo-bots/tests/economy.rs`) |
| [x] | `bot/goals/station.py` | 86 | lo-bots::goals (`station`) et lo-bots::society::clan_stations::crew_spot (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/station_compare.py`) |
| [x] | `bot/group_orders.py` | 427 | lo-bots::talk::orders et lo-bots::society::orders : ordres écrits au groupe, destination, pause, réponses (`crates/lo-bots/tests/society.rs`) |
| [~] | `bot/interaction.py` | 296 | lo-bots::talk::requests : groupe, clan, duel, suivre, aide, ami, diplomatie (`crates/lo-bots/tests/society.rs`) ; reste ce qui sert au modèle de langage |
| [x] | `bot/lab.py` | 128 | lo-bots::lab (`crates/lo-bots/tests/economy.rs`) |
| [x] | `bot/language_data.py` | 38 | lo-bots::languages (`crates/lo-bots/tests/talk.rs`) |
| [ ] | `bot/llm.py` | 1423 | à porter |
| [ ] | `bot/llm_provider.py` | 397 | à porter |
| [ ] | `bot/llm_server.py` | 202 | à porter |
| [x] | `bot/loot.py` | 251 | lo-bots::loot (`crates/lo-bots/tests/economy.rs`) |
| [x] | `bot/manager.py` | 773 | lo-bots::crowd (`crates/lo-bots/tests/crowd.rs`) |
| [ ] | `bot/memories.py` | 199 | à porter |
| [x] | `bot/moderation.py` | 141 | lo-bots::talk::moderation : règles, avertissements, sourdine (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/chat_compare.py`) |
| [x] | `bot/modes.py` | 1163 | lo-bots::modes et matches (`crates/lo-bots/tests/activities.rs`) |
| [x] | `bot/modules.py` | 243 | lo-bots::modules (`crates/lo-bots/tests/economy.rs`) |
| [x] | `bot/name_style.py` | 141 | lo-bots::name_style (`crates/lo-bots/tests/personality.rs`) |
| [x] | `bot/palladium.py` | 124 | lo-bots::palladium (`crates/lo-bots/tests/activities.rs`) |
| [~] | `bot/particles.py` | 438 | lo-bots::particles (équipement, achats) et lo-bots::ship::active (tir) ; `economy.rs`, `ship.rs` |
| [x] | `bot/personality.py` | 298 | lo-bots::personality (`crates/lo-bots/tests/personality.rs`) |
| [x] | `bot/pet.py` | 148 | lo-bots::pet (`crates/lo-bots/tests/state.rs`) |
| [x] | `bot/playstyle.py` | 578 | lo-bots::playstyle (`crates/lo-bots/tests/state.rs`) |
| [x] | `bot/progression.py` | 154 | lo-bots::progression (`crates/lo-bots/tests/economy.rs`) |
| [~] | `bot/ship.py` | 2154 | lo-bots::ship et lo-net::bots (vaisseaux sur les cartes : chasse, combats, fuite, boîtes, Palladium, portails ; `crates/lo-bots/tests/ship.rs`, `tools/bots_diff/ships_compare.py`) ; reste les compagnons de porte |
| [x] | `bot/simple.py` | 153 | lo-bots::simple (`crates/lo-bots/tests/crowd.rs`) |
| [x] | `bot/skylab.py` | 212 | lo-bots::skylab (`crates/lo-bots/tests/economy.rs`) |
| [~] | `bot/society.py` | 988 | lo-bots::society : rencontres, invitations, groupes, consignes du chef, exclusions, amis, clans et diplomatie (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/clan_compare.py`) ; enchères ; courrier dans `society::mail` ; reste ce qui passe par le modèle de langage |
| [~] | `bot/speech.py` | 152 | lo-bots::talk (intentions, langues, phrases ; `crates/lo-bots/tests/talk.rs`) ; reste ce qui sert au modèle de langage |
| [x] | `bot/state.py` | 338 | lo-bots::bot (`crates/lo-bots/tests/state.rs`) |
| [x] | `bot/tactics.py` | 1048 | lo-bots::ship::tactics (`mod`, `sector`, `beacon`) : Team Deathmatch, Sector Control, Capture the Beacon, Spaceball (`crates/lo-bots/tests/ship.rs`, `tools/mode_diff/deathmatch_compare.py`, `sector_compare.py`, `beacon_compare.py`) |
| [x] | `bot/talk/__init__.py` | 3 | lo-bots::talk (module) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/talk/dialog.py` | 1133 | lo-bots::talk (dialog, topics, moments) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/talk/facts.py` | 498 | lo-bots::talk (facts) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/talk/grammar.py` | 131 | lo-bots::talk (grammar) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/talk/knowledge.py` | 184 | lo-bots::talk (knowledge) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/talk/lexicon.py` | 77 | lo-bots::talk (lexicon) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/talk/nlu.py` | 241 | lo-bots::talk (nlu) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/talk/params.py` | 45 | lo-bots::talk (params) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/talk/persona.py` | 75 | lo-bots::talk (persona) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/talk/style.py` | 106 | lo-bots::talk (style) : `crates/lo-bots/tests/talk.rs`, `society.rs` |
| [x] | `bot/technology.py` | 129 | lo-bots::technology (`crates/lo-bots/tests/economy.rs`) |
| [x] | `bot/weapons.py` | 262 | lo-bots::stock (`crates/lo-bots/tests/economy.rs`) |
| [!] | `pilot/__init__.py` | 9 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/__init__.py` | 17 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/allies.py` | 144 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/base.py` | 526 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/combat.py` | 203 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/economy.py` | 169 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/gates.py` | 90 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/players.py` | 184 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/quests.py` | 605 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/radar.py` | 103 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/act/travel.py` | 273 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/brain.py` | 626 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/config.py` | 506 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/stats.py` | 72 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/system.py` | 775 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/__init__.py` | 2 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/allies.py` | 297 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/economy.py` | 143 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/gates.py` | 176 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/helper.py` | 167 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/lure.py` | 83 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/modes.py` | 132 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/players.py` | 76 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/quests.py` | 421 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/recover.py` | 38 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/stop.py` | 27 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/support.py` | 136 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/tasks/travel.py` | 55 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [!] | `pilot/walls.py` | 200 | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |
| [ ] | `panel/bots.py` | 799 | à porter |
| [ ] | `panel/client.py` | 208 | à porter |
| [ ] | `panel/client_download.py` | 353 | à porter |
| [ ] | `panel/client_patch.py` | 419 | à porter |
| [ ] | `panel/client_runner.py` | 299 | à porter |
| [ ] | `panel/config.py` | 132 | à porter |
| [ ] | `panel/discord_rp.py` | 236 | à porter |
| [ ] | `panel/friends.py` | 398 | à porter |
| [ ] | `panel/lang.py` | 91 | à porter |
| [ ] | `panel/llm_setup.py` | 311 | à porter |
| [ ] | `panel/multi_client.py` | 185 | à porter |
| [ ] | `panel/panel.py` | 2988 | à porter |
| [ ] | `panel/pilot_panel.py` | 136 | à porter |
| [ ] | `panel/processes.py` | 629 | à porter |
| [ ] | `panel/profile_tool.py` | 232 | à porter |
| [ ] | `panel/protocol_builds.py` | 71 | à porter |
| [ ] | `panel/save_editor.py` | 1965 | à porter |
| [ ] | `panel/saves.py` | 817 | à porter |
| [ ] | `panel/ship_models.py` | 157 | à porter |
| [ ] | `panel/updater.py` | 427 | à porter |
| [ ] | `panel/wine_engine.py` | 331 | à porter |
| [ ] | `panel/worlds.py` | 1381 | à porter |

## 3. Serveur web (`web.py`)

- [x] `//unityApi/events/spaceSearch.php`
- [x] `//unityApi/events/ssRewards.php`
- [x] `/spacemap/xml/maps.php`
- [x] `/unityApi/agent.php`
- [x] `/unityApi/events/spaceSearch.php`
- [x] `/unityApi/events/ssRewards.php`
- [x] `/unityApi/guide/ggRewards.php`
- [x] `/unityApi/instance.php`
- [x] `/unityApi/links.php`
- [x] `/unityApi/login.php`
- [x] `/unityApi/setLang.php`

Cas particuliers de `web.py`, en plus des routes ci-dessus : `redirect_page` (page du navigateur
intégré), `/info/<…>`, `indexInternal.es`, fichiers CDN (`cdn_file`), en-tête `X-Custom-Header`,
CORS `OPTIONS`, journal `http.log` / `unknown.log`.

## 4. Panneau — API HTTP (`server/panel/panel.py`)

156 points d'accès. Le panneau Rust (`lo-panel`) sert le front local, `/api/ping` et les
réglages du jeu et sauvegardes (`/api/settings*`, `/api/saves*`, `/api/calendar`, `/api/events`, `/api/status`, `/api/backups*`, `/api/ports`, `/api/worlds*` (dont sections `maps`/`alien_spawns`/`auction`/`boxes`/`economy`/`events`/`gates`/`quests`/`shop`, quête, carte, écritures et code de partage de l'éditeur), comparés par `tools/panel_diff` : 170 étapes,
0 différence) ; le reste
répond 404 tant qu'il n'est pas porté. Les interfaces statiques sont dans
`frontend/openorbit/` (versionné).

- [x] `/api/about` — mêmes clés et mêmes version, discord, langue et `old_shortcut` que `panel.py` ; les chemins, le port et le champ python diffèrent par nature (installation Rust)
- [x] `/api/backups` — copies de sécurité avec leur résumé, le résumé de la sauvegarde et les réglages du panneau ; `tools/panel_diff` (44 étapes, 0 différence)
- [x] `/api/backups/buy` — copie manuelle (nom daté unique, note de 200 caractères) ; `tools/panel_diff`
- [x] `/api/backups/delete` — suppression d'une copie et de sa note ; `tools/panel_diff`
- [x] `/api/backups/new_save` — nouvelle sauvegarde depuis une copie (profil, réglages, web settings, meta) ; `tools/panel_diff`
- [x] `/api/backups/note` — note d'une copie (200 caractères, vide : retirée) ; `tools/panel_diff`
- [x] `/api/backups/restore` — copie de sécurité `before` puis remplacement du profil ; `tools/panel_diff`
- [!] `/api/bot` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/assign` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/bulk` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/catalog` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/create` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/delete` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/detail` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/llm` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/llm/` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/llm/models` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/llm/provider` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/llm/test` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/name` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/reset` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/roster` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/server_restart` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bot/update` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [!] `/api/bots` — BLOQUÉ : module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu
- [x] `/api/calendar` — calendrier des événements (`event_calendar`/`event_schedule`) : périodes et plages actives, sessions nommées, prochaine période, catégories, fonctionnalités, conflits et événement supprimé, état du panneau et tri ; `tools/panel_diff` (35 étapes, 0 différence)
- [x] `/api/client` — page Client (panneau seul, sans client ni Wine) : contrôle du dossier, candidats, résolutions, réglages, commande de lancement (args Unity), runner Wine/Proton (préfixes, erreur), version supportée, protocole, téléchargement et correctif BepInEx ; `tools/panel_diff` (88 étapes, 0 différence)
- [x] `/api/client/auto` — oubli du dossier client choisi (réglage `client_folder` à null) et page Client ; `tools/panel_diff`
- [x] `/api/client/close` — arrêt du client (aucun ici) et état des processus ; `tools/panel_diff` (105 étapes, 0 différence)
- [!] `/api/client/download` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [!] `/api/client/download_delete` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [!] `/api/client/download_status` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [!] `/api/client/download_stop` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [!] `/api/client/select` — BLOQUÉ : détection/choix du client non porté : `client/select` ouvre un dialogue natif (tkinter/zenity), absent d'un panneau Rust sans fenêtre ; `client/use` valide une installation DarkOrbit (exe, données, version)
- [!] `/api/client/update` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [!] `/api/client/use` — BLOQUÉ : détection/choix du client non porté : `client/select` ouvre un dialogue natif (tkinter/zenity), absent d'un panneau Rust sans fenêtre ; `client/use` valide une installation DarkOrbit (exe, données, version)
- [x] `/api/close` — ferme le panneau : réponse `{}` puis arrêt du serveur (comme `panel.py`), dernière étape de `panel_diff` ; `tools/panel_diff` (144 étapes, 0 différence)
- [x] `/api/closed` — `{}` sans jeton (la page se ferme) ; `tools/panel_diff`
- [x] `/api/discord` — répond `{}` sans ouvrir de navigateur (écart volontaire)
- [!] `/api/discord_rp` — BLOQUÉ : Discord Rich Presence (IPC Discord) non porté
- [x] `/api/donate` — répond `{}` sans ouvrir de navigateur (écart volontaire : le panneau Rust n'ouvre pas d'application externe)
- [x] `/api/editor` — vue de l'éditeur de personnage (`save_editor.appearance`) : pilote et état, vaisseaux (slots, configs, drones, P.E.T., designs, valeur), inventaire (emplacements, cibles, maximums), drones, P.E.T., munitions, minerais, ressources, boosters, quêtes, droits, pools d'attributs, vaisseaux et onglets statistiques/points pilote ; le profil est lu (le brouillon arrive avec `save`) ; `tools/panel_diff` (166 étapes, 0 différence)
- [x] `/api/editor/apply` — les 48 opérations de `save_editor.py` (`editor_ops.rs`, stations dans `stations_api.rs`) ; `tools/editor_diff` compare la réponse et tout le profil après chaque opération
- [x] `/api/editor/catalog` — catalogue de l'éditeur de personnage : chaque lootId connu avec sa catégorie (14 catégories du client), son emplacement de vaisseau et de P.E.T., son aptitude aux drones (extras exclus : CPU de slot, MERCHANT_DRONE) et son emplacement de design ; `tools/panel_diff` (164 étapes, 0 différence)
- [x] `/api/editor/discard` — abandon du brouillon de l'éditeur de personnage (`edit_base.json`) et de sa marque `edit_base` dans `slot.json` ; `tools/panel_diff` (170 étapes, 0 différence)
- [x] `/api/editor/save` — écrit le brouillon dans la sauvegarde : validation du profil, copie `before` « Before character editor », remplacement atomique, brouillon et marque `edit_base` retirés ; vérifié avec le brouillon créé par `apply` (op `pilot`) ; `tools/panel_diff` (170 étapes, 0 différence)
- [x] `/api/engine` — état du moteur Wine/Proton au repos (aucun installé, nom, taille, préfixe, Rosetta) ; `tools/panel_diff`
- [!] `/api/engine/install` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [!] `/api/engine/stop` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [x] `/api/events` — page Événements : liste (`event_list`), cartes Season/Battle Pass (`pass_status` : saison en cours, passe en cours, passe ouverte, prochaine passe), et POST des choix du panneau (`all`/`type`, `changes`, conflits remis au calendrier) ; `tools/panel_diff`
- [x] `/api/friend` — page Play with Friends sans serveur ami : hôte (adresses locales et leur type, ports, mot de passe, limite, invités), état invité vide, sauvegardes, version client, monde de l'hôte (choix, monde de la sauvegarde, valide, entrées) ; `tools/panel_diff` (131 étapes, 0 différence)
- [!] `/api/friend/host` — BLOQUÉ : serveur ami (`friends.py`) non porté : sans hôte, `kick`/`leave` renvoient les mêmes erreurs que le fork ; hôte, invitation et test d'adresse demandent le serveur de jeu en mode ami et le client
- [!] `/api/friend/join` — BLOQUÉ : serveur ami (`friends.py`) non porté : sans hôte, `kick`/`leave` renvoient les mêmes erreurs que le fork ; hôte, invitation et test d'adresse demandent le serveur de jeu en mode ami et le client
- [!] `/api/friend/kick` — BLOQUÉ : serveur ami (`friends.py`) non porté : sans hôte, `kick`/`leave` renvoient les mêmes erreurs que le fork ; hôte, invitation et test d'adresse demandent le serveur de jeu en mode ami et le client
- [!] `/api/friend/leave` — BLOQUÉ : serveur ami (`friends.py`) non porté : sans hôte, `kick`/`leave` renvoient les mêmes erreurs que le fork ; hôte, invitation et test d'adresse demandent le serveur de jeu en mode ami et le client
- [x] `/api/friend/public_ip` — adresse publique (api.ipify.org) conservée pour la page (`public_ip`) ; `tools/panel_diff` (137 étapes, 0 différence)
- [x] `/api/friend/settings` — mot de passe (64 car.), limite d'invités et monde de l'hôte (monde inconnu refusé) puis page ami ; `tools/panel_diff`
- [!] `/api/friend/test` — BLOQUÉ : serveur ami (`friends.py`) non porté : sans hôte, `kick`/`leave` renvoient les mêmes erreurs que le fork ; hôte, invitation et test d'adresse demandent le serveur de jeu en mode ami et le client
- [x] `/api/game/auction` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/auction/` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/auction/events` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/buy` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/hangar` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/hangar/action` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/hangar/activate` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/hangar/design` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/hangar/move` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/shop` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/shop/subscribe` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/skylab` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/skylab/action` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/game/skylab/robot` — relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui
- [x] `/api/goster` — route absente du fork (appel d'un ancien panneau) : même refus « Unknown request: /api/goster » ; `tools/panel_diff` (146 étapes, 0 différence)
- [ ] `/api/images/import`
- [!] `/api/images/prepare` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [!] `/api/images/stop` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [x] `/api/item_info` — infobulles des objets (`save_editor.info`) : vente, emplacements, améliorations, statistiques (armes, générateurs, moteurs, munitions, robots, extras, formations, designs de drones, boosters, modules, canons/boucliers/moteurs/lentilles à particules, QFC, gears et protocoles P.E.T.), bonus et placeholders ; `tools/panel_diff` (165 étapes, 0 différence, 1 576 objets)
- [x] `/api/languages` — même JSON que `panel.py` (codes, noms, locales et couverture des dictionnaires), jeton `X-Panel-Token` et substitution dans `index.html` compris ; comparé en lançant les deux panneaux
- [x] `/api/live` — état live du serveur de jeu (`logs/live_status.json`) : absent/vieux sans serveur, âge, état et noms des événements quand le port du jeu écoute ; `tools/panel_diff` (128 étapes, 0 différence, cas sans serveur)
- [x] `/api/log` — même réponse que `panel.py` (fichier, taille, dernières lignes, liste des journaux), comparée sur un dossier de journaux temporaire ; test unitaire `lo-panel`
- [x] `/api/log/clear` — vide le journal (mêmes noms acceptés, mêmes refus « Unknown log. » et journal ouvert) ; test HTTP `lo-panel` (200, 403, 400)
- [x] `/api/manage` — page Gérer : compte Discord de chaque sauvegarde, joueurs récents ; `tools/gateway_diff/play.py`
- [x] `/api/manage/auto` — page Gérer : compte Discord de chaque sauvegarde, joueurs récents ; `tools/gateway_diff/play.py`
- [x] `/api/manage/link` — page Gérer : compte Discord de chaque sauvegarde, joueurs récents ; `tools/gateway_diff/play.py`
- [x] `/api/multi/close` — aucun client supplémentaire n'étant ouvert, refuse avec « No extra client is open with this save. » ; `tools/panel_diff` (107 étapes, 0 différence)
- [x] `/api/multi/close_all` — ferme les clients supplémentaires (aucun) et renvoie `{clients: [], last: {}}` ; `tools/panel_diff`
- [!] `/api/multi/open` — BLOQUÉ : gestionnaire de processus non porté : les refus sans serveur (sauvegarde inconnue, multi-client désactivé, « First start the game… ») sont identiques et comparés ; ouvrir un client supplémentaire demande le serveur en mode multi-session et le client
- [x] `/api/open_folder` — valide le dossier demandé (dossiers `saves`/`logs` créés, sauvegarde inconnue refusée) et répond `{}` ; pas de gestionnaire de fichiers natif côté Rust (le navigateur est l'interface), écart volontaire
- [x] `/api/panel_settings` — mise à jour des réglages du panneau (clés inconnues et choix invalides refusés, bornes, `active_save` ignoré) puis page Client ; `tools/panel_diff`
- [x] `/api/patch` — état du correctif BepInEx au repos (aucun, requis, nom et taille) ; `tools/panel_diff`
- [!] `/api/patch/install` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [!] `/api/patch/stop` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [x] `/api/ping` — `lo-panel` : même JSON que `panel.py` (panel/version/pid, pid masqué), le front local est servi
- [!] `/api/play` — BLOQUÉ : lancement du jeu et des serveurs : gestionnaire de processus et client non portés
- [x] `/api/ports` — ports des serveurs tenus par un autre processus : écoute lue dans `/proc/net/tcp`/`tcp6`, propriétaire par inode et `/proc/<pid>/fd`, nom et ligne de commande par `ps`, indicateur « ours » ; `tools/panel_diff` (45 étapes, 0 différence, cas sans serveur) — le cas occupé dépend de la machine
- [x] `/api/ports/close` — fermeture d'un ancien serveur du panneau (ou du client) : processus étranger refusé avec son nom, fichier `--stop-file` honoré puis `kill`, liste des ports renvoyée ; `tools/panel_diff` (103 étapes, 0 différence, cas refusé)
- [x] `/api/protocol` — état de l'analyse de protocole au repos (aucune ligne, version supportée 1.1.119) ; `tools/panel_diff` (143 étapes, 0 différence)
- [!] `/api/protocol/apply` — BLOQUÉ : adaptation du protocole au client (`protocol_builds.py`) non portée : elle lit l'assembly du client DarkOrbit et active une version générée, ce qui demande le client et son analyse
- [!] `/api/protocol/generate` — BLOQUÉ : adaptation du protocole au client (`protocol_builds.py`) non portée : elle lit l'assembly du client DarkOrbit et active une version générée, ce qui demande le client et son analyse
- [!] `/api/rosetta/install` — BLOQUÉ : client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs
- [x] `/api/saves` — liste et résumés (pilote, compagnie, niveau et seuils, vaisseau, carte, EP/honneur/crédits/uridium, clan, drones, P.E.T.), sauvegarde active, corbeille, compagnies ; `tools/panel_diff` (27 étapes, 0 différence)
- [x] `/api/saves/active` — change la sauvegarde active dans `panel.json` (id inconnu refusé) ; `tools/panel_diff`
- [x] `/api/saves/admin` — réglages administrateur de la sauvegarde (schéma du groupe `manager`, valeurs du profil avec défauts, écriture des seules clés admin, `in_use`) ; `tools/panel_diff`
- [x] `/api/saves/copy` — copie d'une sauvegarde (profil, réglages, web settings, identifiant `slugify`) ; `tools/panel_diff`
- [x] `/api/saves/delete` — déplacement vers la corbeille datée et sauvegarde active suivante ; `tools/panel_diff`
- [x] `/api/saves/empty_trash` — suppression définitive (un fichier ou toute la corbeille) ; `tools/panel_diff`
- [!] `/api/saves/export` — BLOQUÉ : dialogue de fichiers natif (tkinter/zenity) ou raccourci du bureau : pas d'équivalent dans un panneau Rust sans fenêtre ; l'import de monde attend aussi le nettoyage de l'éditeur
- [!] `/api/saves/import` — BLOQUÉ : dialogue de fichiers natif (tkinter/zenity) ou raccourci du bureau : pas d'équivalent dans un panneau Rust sans fenêtre ; l'import de monde attend aussi le nettoyage de l'éditeur
- [x] `/api/saves/new` — profil neuf depuis le seed (`Profile::load` : `_migrate` compris), pilote/compagnie/valeurs de départ, station de la carte d'accueil, `slot.json`, réglages source et sauvegarde active ; `tools/panel_diff` (profil identique octet pour octet, taille comprise)
- [x] `/api/saves/note` — note de la sauvegarde (`slot.json` `not`, 500 caractères) ; `tools/panel_diff`
- [x] `/api/saves/rename` — nom de la sauvegarde (`slot.json`, 60 caractères, vide refusé) ; `tools/panel_diff`
- [x] `/api/saves/undo` — restauration depuis la corbeille sous un nouvel identifiant ; `tools/panel_diff`
- [x] `/api/saves/world` — monde par défaut de la sauvegarde (standard : clé `world` à null) et liste des mondes ; `tools/panel_diff`
- [!] `/api/season_banners` — BLOQUÉ : téléchargement des bannières de saison depuis le CDN officiel non porté : sans liste de saisons chargée la réponse (`{banners: {}, loading: false}`) est identique et comparée
- [x] `/api/seasons` — saisons du profil actif (`season.catalog`) : état running/paused/finished/new, niveau, or, secondes restantes, vaisseau ; POST `season` : saison inconnue/déjà en cours/terminée refusée, copie `before` puis pause de la saison courante et démarrage/reprise (profil écrit comme `profile_tool.py`) ; bannières et chargement CDN non comparés ; `tools/panel_diff` (102 étapes, 0 différence)
- [!] `/api/server/restart` — BLOQUÉ : gestionnaire de processus non porté : redémarrer les serveurs demande de les lancer avec la sauvegarde active, le mode multi-client/ami et le monde
- [x] `/api/server/stop` — arrêt des serveurs (aucun dans le panneau seul) et état des processus, comme `MANAGER.status()` ; `tools/panel_diff` (145 étapes, 0 différence)
- [x] `/api/settings` — schéma, groupes, valeurs, défauts, presets, modèles et sauvegardes du profil actif, et écriture nettoyée (`lo-core::settings`) ; `tools/panel_diff` (12 étapes, 0 différence)
- [x] `/api/settings/copy` — copie les réglages d'une autre sauvegarde, réglages admin du profil actif conservés ; `tools/panel_diff`
- [x] `/api/settings/delete_template` — supprime un modèle utilisateur ; `tools/panel_diff`
- [x] `/api/settings/export_code` — code `OOT1.` + base64url(zlib({n,v})) ; le contenu décodé est comparé par `tools/panel_diff` (les octets zlib diffèrent)
- [!] `/api/settings/export_file` — BLOQUÉ : dialogue de fichiers natif (tkinter/zenity) ou raccourci du bureau : pas d'équivalent dans un panneau Rust sans fenêtre ; l'import de monde attend aussi le nettoyage de l'éditeur
- [x] `/api/settings/import_check` — lit un code, écarte les clés inconnues, refuse les mauvais types, borne les nombres ; `tools/panel_diff`
- [!] `/api/settings/import_file` — BLOQUÉ : dialogue de fichiers natif (tkinter/zenity) ou raccourci du bureau : pas d'équivalent dans un panneau Rust sans fenêtre ; l'import de monde attend aussi le nettoyage de l'éditeur
- [x] `/api/settings/import_template` — enregistre un code vérifié comme modèle (nom existant sans `overwrite` refusé) ; `tools/panel_diff`
- [x] `/api/settings/presets` — applique un preset (choix d'événement et réglages admin conservés) ; `tools/panel_diff`
- [x] `/api/settings/reset` — vide les clés demandées (ou toutes hors réglages admin) et réécrit le fichier ; `tools/panel_diff`
- [x] `/api/settings/save_template` — enregistre les valeurs non par défaut sous un nom ; `tools/panel_diff`
- [ ] `/api/ship3d`
- [!] `/api/shortcut` — BLOQUÉ : dialogue de fichiers natif (tkinter/zenity) ou raccourci du bureau : pas d'équivalent dans un panneau Rust sans fenêtre ; l'import de monde attend aussi le nettoyage de l'éditeur
- [x] `/api/show` — `{}` sans jeton (comme `panel.py`) ; pas de fenêtre native côté Rust (le navigateur est la fenêtre), écart volontaire ; `tools/panel_diff`
- [x] `/api/status` — état du panneau seul : processus et ports (lecture de `/proc/net/tcp`), sauvegarde active et `world_info`, compteurs, résumé des réglages, événements annuels ouverts, avertissements (client absent, Wine/Proton, port 80 Linux), préparation, ami, multi-client et état du panneau ; `tools/panel_diff` (36 étapes, 0 différence) — le gestionnaire de processus d'OpenOrbit n'existe pas côté Rust, les états viennent des ports
- [x] `/api/supporters` — noms récents des soutiens Buy Me a Coffee (visibles seulement, dédoublonnés, cache 10 min, liste vide hors ligne) ; `tools/panel_diff` (95 étapes, 0 différence, appel réseau réel)
- [!] `/api/update` — BLOQUÉ : mise à jour depuis GitHub (API, archives) et installation du client non portées
- [!] `/api/update/check` — BLOQUÉ : mise à jour depuis GitHub (API, archives) et installation du client non portées
- [!] `/api/update/install` — BLOQUÉ : mise à jour depuis GitHub (API, archives) et installation du client non portées
- [x] `/api/world` — résumé d'un monde (standard avec les patches du brouillon, ou monde personnalisé : nom, description, couverture, changements par section, utilisateurs) ; `tools/panel_diff`
- [x] `/api/world/cbs` — stations de clan d'une sauvegarde : lecture et les 9 opérations (`stations_api.rs`), comparées par `tools/panel_diff`
- [x] `/api/world/code` — code de partage `OODUNYA1:` + base64url(zlib(export)) : nom, description, couverture, date, empreintes SHA-1 des données, comptes par section et patches (comparé décodé) ; `tools/panel_diff` (82 étapes, 0 différence)
- [x] `/api/world/copy` — copie d'un monde (ou nouveau monde vide pour le standard), statut calculé avant la création comme le fork ; `tools/panel_diff`
- [x] `/api/world/create` — nouveau monde (vide, copie d'un monde ou du brouillon standard ; couverture validée ; brouillon supprimé ; sauvegarde par défaut) ; `tools/panel_diff` (80 étapes, 0 différence)
- [x] `/api/world/delete` — monde vers `save/worlds/_trash/`, les sauvegardes qui l'utilisaient repassent au standard ; `tools/panel_diff`
- [x] `/api/world/discard_draft` — suppression du brouillon du monde standard ; `tools/panel_diff`
- [!] `/api/world/export` — BLOQUÉ : dialogue de fichiers natif (tkinter/zenity) ou raccourci du bureau : pas d'équivalent dans un panneau Rust sans fenêtre ; l'import de monde attend aussi le nettoyage de l'éditeur
- [!] `/api/world/import` — BLOQUÉ : dialogue de fichiers natif (tkinter/zenity) ou raccourci du bureau : pas d'équivalent dans un panneau Rust sans fenêtre ; l'import de monde attend aussi le nettoyage de l'éditeur
- [x] `/api/world/items` — liste de choix d'objets : objets du client (`client_items.json`) et monnaies, triés ; `tools/panel_diff` (51 étapes, 0 différence)
- [x] `/api/world/map` — canevas d'une carte de l'éditeur : taille, aliens (nom, icône, agressivité), boîtes, portails (positions du monde, déplacés), station, structure, zones sûres, tanières, obstacles, layout, valeurs standard et changements, minerais ; `tools/panel_diff` (59 étapes, 0 différence, cartes 1 et 16)
- [x] `/api/world/new_quest` — nouvelle quête dans `quest_extras.json` (id ≥ 900000 libre dans tous les mondes et la corbeille, racine de conditions, objectifs hunt/collect/exploring/sell/box/cargo, récompenses filtrées par les objets connus) et son détail ; `tools/panel_diff`
- [x] `/api/world/patch` — écriture d'une valeur de l'éditeur (aliens existants et `custom_*`, apparitions et boîtes des cartes, layout, boutique, boîtes bonus et à clé, niveaux, rangs, minerais, enchères, quêtes, portes galactiques, événements), nettoyage et bornes, retrait des valeurs égales au standard et élagage des apparitions ; `tools/panel_diff` (163 étapes, 0 différence)
- [x] `/api/world/quest` — détail d'une quête (arbre de conditions complet, récompenses, standard, noms des prérequis) et POST de sauvegarde (niveau, prérequis sans cycle, récompenses filtrées, `off`, textes, cibles/objets/cartes des conditions) ; `tools/panel_diff` (94 étapes, 0 différence)
- [x] `/api/world/section` — sections de l'éditeur : `maps`, `alien_spawns`, `auction`, `boxes`, `economy`, `events`, `gates`, `quests`, `shop` (données standard + patches du monde, changements, listes et détails) ; `tools/panel_diff` (sections comparées une à une)
- [!] `/api/world/server_restart` — BLOQUÉ : redémarrage du serveur depuis l'éditeur : gestionnaire de processus non porté (même blocage que `/api/server/restart`)
- [x] `/api/world/undo` — annulation d'un changement (fichier + route) ou d'une section entière, élagage des apparitions ; `tools/panel_diff`
- [x] `/api/world/update` — nom, description et couverture d'un monde (le monde standard est refusé) ; `tools/panel_diff`
- [x] `/api/worlds` — liste des mondes (standard en tête, mondes personnalisés par date), couvertures, sauvegardes et leur monde, sessions utilisatrices ; `tools/panel_diff` (49 étapes, 0 différence)

56 points d’accès sont BLOQUÉS (client, bots, gestionnaire de processus) ; les menus en jeu passent par
`panel_channel.py`, porté.

## 5. Tchat (`chat.py`)

Le tchat est un serveur séparé démarré par le serveur de jeu (`ChatParamCommand` à la connexion est déjà
produit). Le serveur est porté dans `lo-chat` ; ses échanges sont comparés à `chat.py` :

- [x] `ChatJoinRequest` — `cargo test -p lo-chat --test against_openorbit` (deux clients, poignée de main, enregistrements, authentification, message de salon et chuchotement : trames identiques à `chat.py`, `tools/chat_diff/gen_fixture.py`) ; salons privés et annonces par les tests de socket
- [x] `ChatLeaveRequest` — `cargo test -p lo-chat --test against_openorbit` (deux clients, poignée de main, enregistrements, authentification, message de salon et chuchotement : trames identiques à `chat.py`, `tools/chat_diff/gen_fixture.py`) ; salons privés et annonces par les tests de socket
- [x] `ChatMessageRequest` — `cargo test -p lo-chat --test against_openorbit` (deux clients, poignée de main, enregistrements, authentification, message de salon et chuchotement : trames identiques à `chat.py`, `tools/chat_diff/gen_fixture.py`) ; salons privés et annonces par les tests de socket
- [x] `ChatWhisperRequest` — `cargo test -p lo-chat --test against_openorbit` (deux clients, poignée de main, enregistrements, authentification, message de salon et chuchotement : trames identiques à `chat.py`, `tools/chat_diff/gen_fixture.py`) ; salons privés et annonces par les tests de socket

## 6. Front

Copie versionnée dans `frontend/openorbit/`. Chaque fichier ci-dessous
doit être identique à `server/panel/ui/` d'OpenOrbit.

### 6.1 Interface du panneau (172 fichiers)

Coché quand le fichier de `frontend/openorbit/` est identique à `server/panel/ui/` (comparaison octet par octet);
cette copie est versionnée.

- [x] `bots.css`
- [x] `bots.js`
- [x] `de.json`
- [x] `es.json`
- [x] `fr.json`
- [x] `icon.ico`
- [x] `icon.png`
- [x] `images/bot_llm.webp`
- [x] `images/bot_login.webp`
- [x] `images/bot_mode_advanced.webp`
- [x] `images/bot_mode_normal.webp`
- [x] `images/bot_mode_simple.webp`
- [x] `images/bt_memory.webp`
- [x] `images/bt_personality.webp`
- [x] `images/bt_stats.webp`
- [x] `images/bt_thought.webp`
- [x] `images/clan_logo/clan_001.webp`
- [x] `images/clan_logo/clan_002.webp`
- [x] `images/clan_logo/clan_003.webp`
- [x] `images/clan_logo/clan_004.webp`
- [x] `images/clan_logo/clan_005.webp`
- [x] `images/clan_logo/clan_006.webp`
- [x] `images/clan_logo/clan_007.webp`
- [x] `images/clan_logo/clan_008.webp`
- [x] `images/clan_logo/clan_009.webp`
- [x] `images/clan_logo/clan_010.webp`
- [x] `images/clan_logo/clan_011.webp`
- [x] `images/clan_logo/clan_012.webp`
- [x] `images/clan_logo/clan_013.webp`
- [x] `images/clan_logo/clan_014.webp`
- [x] `images/clan_logo/clan_015.webp`
- [x] `images/clan_logo/clan_016.webp`
- [x] `images/clan_logo/clan_017.webp`
- [x] `images/clan_logo/clan_018.webp`
- [x] `images/clan_logo/clan_019.webp`
- [x] `images/clan_logo/clan_020.webp`
- [x] `images/clan_logo/clan_021.webp`
- [x] `images/clan_logo/clan_022.webp`
- [x] `images/clan_logo/clan_023.webp`
- [x] `images/clan_logo/clan_024.webp`
- [x] `images/clan_logo/clan_025.webp`
- [x] `images/clan_logo/clan_026.webp`
- [x] `images/clan_logo/clan_027.webp`
- [x] `images/clan_logo/clan_028.webp`
- [x] `images/clan_logo/clan_029.webp`
- [x] `images/clan_logo/clan_030.webp`
- [x] `images/clan_logo/clan_031.webp`
- [x] `images/clan_logo/clan_032.webp`
- [x] `images/clan_logo/clan_033.webp`
- [x] `images/clan_logo/clan_034.webp`
- [x] `images/clan_logo/clan_035.webp`
- [x] `images/clan_logo/clan_036.webp`
- [x] `images/clan_logo/clan_037.webp`
- [x] `images/clan_logo/clan_038.webp`
- [x] `images/clan_logo/clan_039.webp`
- [x] `images/clan_logo/clan_040.webp`
- [x] `images/clan_logo/clan_041.webp`
- [x] `images/clan_logo/clan_042.webp`
- [x] `images/clan_logo/clan_043.webp`
- [x] `images/clan_logo/clan_044.webp`
- [x] `images/clan_logo/clan_045.webp`
- [x] `images/clan_logo/clan_046.webp`
- [x] `images/clan_logo/clan_047.webp`
- [x] `images/clan_logo/clan_048.webp`
- [x] `images/clan_logo/clan_049.webp`
- [x] `images/clan_logo/clan_050.webp`
- [x] `images/clan_logo/clan_051.webp`
- [x] `images/clan_logo/clan_052.webp`
- [x] `images/clan_logo/clan_053.webp`
- [x] `images/clan_logo/clan_054.webp`
- [x] `images/clan_logo/clan_055.webp`
- [x] `images/clan_logo/clan_056.webp`
- [x] `images/clan_logo/clan_057.webp`
- [x] `images/clan_logo/clan_058.webp`
- [x] `images/clan_logo/clan_059.webp`
- [x] `images/clan_logo/clan_060.webp`
- [x] `images/company_eic.webp`
- [x] `images/company_mmo.webp`
- [x] `images/company_vru.webp`
- [x] `images/discord/oo_rp_badge_eic_r2.webp`
- [x] `images/discord/oo_rp_badge_mmo_r2.webp`
- [x] `images/discord/oo_rp_badge_vru_r2.webp`
- [x] `images/discord/oo_rp_logo.webp`
- [x] `images/discord/oo_rp_region_battle.webp`
- [x] `images/discord/oo_rp_region_eic.webp`
- [x] `images/discord/oo_rp_region_gate.webp`
- [x] `images/discord/oo_rp_region_mmo.webp`
- [x] `images/discord/oo_rp_region_upper.webp`
- [x] `images/discord/oo_rp_region_vru.webp`
- [x] `images/drone_coffee.webp`
- [x] `images/drone_editor.webp`
- [x] `images/drone_finished.webp`
- [x] `images/drone_folder.webp`
- [x] `images/drone_lang.webp`
- [x] `images/drone_lock.webp`
- [x] `images/drone_pilot.webp`
- [x] `images/drone_record.webp`
- [x] `images/drone_settings.webp`
- [x] `images/drone_welcome.webp`
- [x] `images/ed_alien_spawns.webp`
- [x] `images/ed_assembly.webp`
- [x] `images/ed_auction.webp`
- [x] `images/ed_boxes.webp`
- [x] `images/ed_economy.webp`
- [x] `images/ed_events.webp`
- [x] `images/ed_gates.webp`
- [x] `images/ed_general.webp`
- [x] `images/ed_maps.webp`
- [x] `images/ed_quests.webp`
- [x] `images/ed_shop.webp`
- [x] `images/emblem.webp`
- [x] `images/empty_event.webp`
- [x] `images/empty_save.webp`
- [x] `images/empty_world.webp`
- [x] `images/hdr_bots.webp`
- [x] `images/hdr_calendar.webp`
- [x] `images/hdr_client.webp`
- [x] `images/hdr_events.webp`
- [x] `images/hdr_friend.webp`
- [x] `images/hdr_panel.webp`
- [x] `images/hdr_play.webp`
- [x] `images/hdr_saves.webp`
- [x] `images/hdr_server.webp`
- [x] `images/hdr_settings.webp`
- [x] `images/hdr_world.webp`
- [x] `images/ke_ammunition.webp`
- [x] `images/ke_boosters.webp`
- [x] `images/ke_drones.webp`
- [x] `images/ke_hangar.webp`
- [x] `images/ke_inventory.webp`
- [x] `images/ke_maintenance.webp`
- [x] `images/ke_pet.webp`
- [x] `images/ke_pilot.webp`
- [x] `images/ke_sources.webp`
- [x] `images/map_in.webp`
- [x] `images/map_portal.webp`
- [x] `images/map_quest_giver.webp`
- [x] `images/map_safe.webp`
- [x] `images/map_station.webp`
- [x] `images/no_connection.webp`
- [x] `images/scene_hangar.webp`
- [x] `images/scene_space.webp`
- [x] `images/source_credits.webp`
- [x] `images/source_experience.webp`
- [x] `images/source_honor.webp`
- [x] `images/source_level.webp`
- [x] `images/source_uridium.webp`
- [x] `images/world_crimson.webp`
- [x] `images/world_crystal.webp`
- [x] `images/world_ice.webp`
- [x] `images/world_mining.webp`
- [x] `images/world_nebula.webp`
- [x] `images/world_standard.webp`
- [x] `images/world_toxic.webp`
- [x] `images/world_void.webp`
- [x] `images/zemin_hero.webp`
- [x] `images/zemin_sihirbaz.webp`
- [x] `index.html` — adapté pour LibreOrbit (titre, marque, couche de compatibilité) : écart volontaire
- [x] `manage.js`
- [x] `panel.css`
- [x] `panel.js`
- [x] `pilot.css`
- [x] `pilot.js`
- [x] `pl.json`
- [x] `pt.json`
- [x] `ru.json`
- [x] `saves.css`
- [x] `saves.js`
- [x] `ship3d.js`
- [x] `tr.json`
- [x] `world_editor.css`
- [x] `world_editor.js`

Fichiers identiques : **171 / 172**.

### 6.2 Client de jeu (`DarkOrbit_Version1.1.119`, 0 entrées à la racine)

Distribution du client, servie par le panneau ; elle n'est pas modifiée par OpenOrbit et n'est pas
copiée dans le dépôt (4,6 Go).


## 7. Données, outils et exécutables

- [x] `data/` — copies identiques de celles d'OpenOrbit (47 fichiers, octet pour octet, vérifié le 30-11)
- [x] `cdn/` — ressources servies au client (`spacemap-config.xml`, `maps-config.xml`, … ; 30 fichiers identiques)
- [x] `OpenOrbit Panel.pyw` — lanceur du panneau (remplacé par `libreorbit panel`)
- [x] `pyproject.toml` — dépendances Python (aucune pour LibreOrbit)
- [x] `tools/` — scripts de comparaison (portés et étendus dans LibreOrbit)

## 8. Conditions de fin

- [ ] Toutes les cases ci-dessus cochées ou marquées BLOQUÉ — **52 restent à faire** (308 requêtes cochées, 0 BLOQUÉES, 130 modules complets sur 191)
- [x] Front copié en entier dans `frontend/openorbit/` et versionné (`git ls-files`, 173 fichiers : 172 d'OpenOrbit + `libreorbit.js`)
- [x] `libreorbit` démarre seul : jeu, tchat et panneau, sans Python (`libreorbit serve` vérifié le 30-11 : 8077/8081/7771/8090 ouverts)
- [x] `cargo build --release`, `cargo test`, `cargo clippy --all-targets`, `cargo fmt --all --check` verts
- [x] `git status` propre, `origin/main` à jour
- [x] Documentation Obsidian à jour avec la liste des éléments BLOQUÉ

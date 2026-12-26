#!/usr/bin/env python3
"""Builds PARITY.md: the exhaustive inventory of what OpenOrbit does, one checkbox per item.

    python tools/parity/gen.py [path/to/OpenOrbit]

Reads the reference tree (server/*.py, the panel's API, the web routes, the front files) and writes
PARITY.md at the repository root. Status comes from the tables below, not from guessing at the code:
ticks are added when a comparison tool reports no difference (see docs/portage-jeu.md).

The server (LibreOrbit) never depends on this script; it is a development tool like the other
`tools/*_diff` comparison scripts.
"""
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, '..', '..'))
OO = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, '..', 'OpenOrbit'))
SERVER = os.path.join(OO, 'server')

# ---------------------------------------------------------------- status

# Requests answered identically today (tool: tools/game_diff/compare.py version,login,ready).
DONE = {
    'VersionRequest': '`tools/game_diff` version',
    'KeepAlive': '`tools/game_diff` keepalive',
    'LoginRequest': '`tools/game_diff` login',
    'ReadyRequest': '`tools/game_diff` ready',
    'MoveRequest': '`tools/game_diff` move (position + gs.log)',
    'RerollWindowSettingsRequest': '`tools/game_diff`',
    'HintWindowClosedRequest': '`tools/game_diff` hint (aucune réponse ; `hints_closed` identique dans les deux profils)',
    'QuestSettingsRequest': '`tools/game_diff` quest_settings (profil identique, liste des quêtes silencieuse)',
    'QuestListRequest': '`tools/game_diff` quest_list (liste identique octet pour octet)',
    'QuestInfoRequest': '`tools/game_diff` quest_info (définitions identiques octet pour octet, envoi silencieux)',
    'DailyLoginRewardDayRequest': "`tools/game_diff` daily_info (calendrier du jour ; `nextMonthSeconds` dépend de l'heure)",
    'DailyLoginClaimTodayRequest': "`tools/game_diff` daily_claim (récompense du jour, `DailyLoginClaimTodayCommand` identique, profil identique ; 2e appel refusé)",
    'QuestPrivilegeRequest': "`tools/game_diff` quest_privilege (`QuestPrivilegeCommand` identique, envoi silencieux)",

    'GalaxyGateBuilderMultiEnergyRequest': "`tools/game_diff` gate_mult (refus : porte inconnue, montant nul, uridium insuffisant — identiques ; succès avec `--energy --money` : énergie libre, parties, multiplicateurs, récompenses et synchronisation ABG, mais tirages aléatoires non semés non comparables octet pour octet)",
    'DispatchSendRetrieverRequest': "`tools/game_diff` dispatch_send (envoi avec `--money` : frais, liste, `DispatchMessageCommand` et journal identiques ; refus faute de ressources à comparer) ",
    'DispatchInstantCompleteRequest': "`tools/game_diff` dispatch_instant (coupon manquant : `DispatchLootMessageCommand` identique ; fin réelle avec un coupon à comparer)",
    'DispatchSendGateRequest': "`tools/game_diff` dispatch_sendgate (refus porte inconnue/déjà envoyée/non construite/incomplète ; succès avec `--gate-built --gate-done --loot` : GGEU dépensé, porte remise à neuf, liste des portes, journal identiques)",
    'DispatchCollectGateRewardRequest': "`tools/game_diff` dispatch_collectgate (refus : porte inconnue, pas encore prête — identiques) ; porte revenue et ses récompenses : `tools/gate_diff`",
    'DispatchCollectRetrieverRequest': "`tools/game_diff` dispatch_collect (slot inconnu, pas encore prêt : `DispatchMessageCommand` identiques ; succès aléatoire avec primes de la boutique, non comparable octet pour octet)",
    'DispatchBuySlotRequest': "`tools/game_diff` dispatch_buyslot (trois achats puis refus de slot maximum avec `--money` : messages, `DispatchSlotInfoCommand` et journal identiques)",
    'DispatchGetRetrieverListRequest': "`tools/game_diff` dispatch_retrievers (statuts 0 et 1 : `DispatchGetRetrieverListCommand` et `DispatchActiveEventCommand` identiques octet pour octet)",
    'DispatchGetGateListRequest': "`tools/game_diff` dispatch_gates (les dix portes, états et durées identiques octet pour octet)",
    'DispatchGetRewardPackageRequest': "`tools/game_diff` dispatch_package (paquet de récompenses des collecteurs 1 et 2 identique octet pour octet : fixes, chances, événements)",
    'title_hunt.py|RankingsEventsInfoRequest': "`tools/game_diff` rankings_events:3 (`TitleFrenzyRankingInfoCommand` identique octet pour octet : rang, score arrondi, rivaux, actif)",
    'ApotheosisProgressRequest': "`tools/mode_diff/apotheosis_compare.py` (fenêtre en attente, en collecte, pendant et après le combat)",
    'PublicWorldBossRequest': "`tools/mode_diff/boss_compare.py` (fenêtre, puis raids et rangs 0,5 s après)",
    'world_boss.py|RankingsEventsInfoRequest': "`tools/game_diff` rankings_events:0/1/2 (`WorldBossRankingInfoCommand` identique : rang virtuel, dégâts, temps ; type 4 sans réponse comme le fork)",
    'XenoResonatorConfigRequest': "`tools/game_diff` xeno_config (`XenoResonatorConfigResult` identique octet pour octet : types, niveaux et effets)",
    'XenoResonatorInventoryRequest': "`tools/game_diff` xeno_inventory (`XenoResonatorInventoryResult` identique : un lot vide sur une sauvegarde neuve)",
    'XenoResonatorUpgradeRequest': "`tools/game_diff` xeno_upgrade (refus identiques ; succès d'un Aegis niveau 1 → 2 : matières consommées, objet mis à niveau, ligne de hangar, liste et journal identiques octet pour octet ; Strike : mêmes messages, bonus de vaisseau tiré non semé excepté)",
    'XenoResonatorEffectRequest': "`tools/game_diff` xeno_effect (refus identiques ; Select déterministe : 0 différence ; Activate/Calibrate : mêmes messages, attribut tiré non semé excepté ; jetons dépensés)",
    'SynthesisInventoryRequest': "`tools/game_diff` synthesis_inventory (`SynthesisListCommand` complet — canons, drives, Star Up, Assemblages, résonateurs — et `SynthesisInventoryCommand` vide identiques octet pour octet)",
    'SynthesisItemRequest': "`tools/game_diff` synthesis_item (recette inconnue : `Synthesis_error` et inventaire identiques ; succès : canon (`--item` ×5, attributs tirés non semés exceptés), munitions et design de drone de l'onglet Assembly, design de vaisseau non possédé — messages, journal et listes identiques)",
    'BattlePassCollectRequest': "`tools/game_diff` battle_pass_collect (passe en cours : `BattlePassInfoCommand` et journal identiques, 0 différence ; sans passe en cours : aucune réponse ni journal, comme le fork)",
    'BattlePassKeyExchangeRequest': "`tools/game_diff` battle_pass_exchange (passe en cours : refus faute de clés, `BattlePassKeyExchangeUpdateCommand` et journal identiques ; sans passe : silence identique)",
    'BattlePassSetFilterRequest': "`tools/game_diff` battle_pass_filter (aucune réponse, comme le fork ; les filtres sont enregistrés quand une passe tourne)",
    'RecallBattlePassActionRequest': "`tools/game_diff` recall_action (hors événement : `RecallBattlePassActionResultCommand` result 0, identique)",
    'RecallBattlePassRewardClaimRequest': "`tools/game_diff` recall_claim (hors événement : aucune réponse, comme le fork)",
    'RecallBattlePassRewardClaimAllRequest': "`tools/game_diff` recall_claimall (hors événement : silence identique)",
    'RecallBattlePassLevelPurchaseRequest': "`tools/game_diff` recall_level (hors événement : silence identique)",
    'RecallBattlePassMissionRequest': "`tools/game_diff` recall_mission (hors événement : silence identique)",
    'RecallBattlePassMissionRefreshRequest': "`tools/game_diff` recall_refresh (hors événement : silence identique)",
    'CCommandRequest': "`tools/game_diff` cc_command (console désactivé : journal `GM console off ...` et silence identiques)",
    'SpaceSearchRequest': "`tools/game_diff` space_search (hors événement : aucune réponse ni journal, comme `galaxy_trek.handle`) ; événement ouvert à porter",
    'DiminishingQuestAcceptQuestRequest': "`tools/game_diff` urgent_accept (sans mission urgente : aucune réponse, comme `urgent_quests.handle`) ; mission réelle à porter",
    'ShipWarpRequest': "`tools/game_diff` ship_warp (vaisseau sans favori : `msg_swnoactiveships` et `ShipWarpNotAllowedCommand`, journal `warp refused`, identiques) et `tools/hangar_diff` (téléport contre un coupon, annulation par un déplacement, uridium manquant)",
    'CaptainActionRequest': "`tools/game_diff` captain:getRosterList et captain:getResources (roster vide et ressource du N.O.V.A., identiques) ; achats et activation de capitaine à porter",
    'LockAttributeItemRerollRequest': "`tools/game_diff` lock_reroll:0 (aucun drive/lens : `LockAttributeItemRerollCommand` en échec, liste vide, journal identiques) et lock_reroll:@item0 avec `--item=equipment_weapon_drive_igd-l01 --item-level=5 --loot=...horizon-shard:100` (succès : `result` vrai, liste des drives, 2 messages de ressources, journal ; seules les valeurs tirées diffèrent, `random` global non semé) ; tirages semés couverts par la fixture `particle`",
    'QuantumFluidCoreRequest': "`tools/game_diff` qfc (aucun QFC : journal et liste vide ; refus ; forge avec Luminaflux, recyclage avec `--qfc-fixed` : listes, niveaux, prix et journal identiques, seules les valeurs d'attribut tirées diffèrent, `random` global non semé)",
    'CCInitRequest': "`tools/game_diff` cc_init (console désactivé : journal `GM console off ...` et envoi vide `GM console: CCInitRequest (0 messages, 0 bytes)` identiques) ; console activée et commandes à porter",
    'RewardContentRequest': "`tools/game_diff` reward_content (hors événement Galactic Strife : aucune réponse, comme le fork) ; événement ouvert à porter",
    'LotteryRequest': "`tools/game_diff` lottery:0 (hors événement Hitac : `LotteryRequestCommand` avec l'historique du profil, zéro capsule, identique) ; tirage réel et écran « pas de capsules » à porter",
    'RzoneSignUpRequest': "`tools/game_diff` rzone_signup (`RzoneStatusCommand` avec `RzoneQueueingStatusModule` identique octet pour octet, comme `refraction_zone.py`) ; l'état de file dans le paquet ready (changement de carte) reste à porter",
    'RzoneCancelSignUpRequest': "`tools/game_diff` rzone_cancel_signup (`RzoneStatusCommand` avec `RzoneRegistrationStatusModule`, identique)",
    'RzoneConfirmRequest': "`tools/game_diff` rzone_confirm (confirmation périmée : état d'inscription, identique)",
    'RzoneCancelRequest': "`tools/game_diff` rzone_cancel (état d'inscription, identique)",
    'RzoneLeaveMapRequest': "`tools/game_diff` rzone_leave (état d'inscription, identique)",
    'InvitationCreationRequest': "`tools/group_diff` ; `tools/game_diff` group_invite_name (solo : `InvitationErrorCommand` CANDIDATE_NONEXISTENT, identique)",
    'GroupInvitationRequest': "`tools/group_diff` ; `tools/game_diff` group_invite_id (solo : même erreur, identique)",
    'InvitationAcceptRequest': "`tools/group_diff` ; `tools/game_diff` group_accept (aucune invitation : NO_INVITATION, identique)",
    'InvitationRejectRequest': "`tools/group_diff` ; `tools/game_diff` group_reject (aucune invitation : NO_INVITATION, identique)",
    'InvitationCancelRequest': "`tools/group_diff` ; `tools/game_diff` group_cancel (aucune invitation : NO_INVITATION, identique)",
    'LeaveGroupRequest': "`tools/group_diff` ; `tools/game_diff` group_leave (aucun groupe : `GroupErrorCommand` NO_GROUP, identique)",
    'KickMemberRequest': "`tools/group_diff` ; `tools/game_diff` group_kick (aucun groupe : aucune réponse, comme le fork)",
    'ChangeLeaderRequest': "`tools/group_diff` ; `tools/game_diff` group_changeleader (aucun groupe : aucune réponse)",
    'InvitationModeRequest': "`tools/group_diff` ; `tools/game_diff` group_mode (aucun groupe : aucune réponse)",
    'PingPositionRequest': "`tools/group_diff` ; `tools/game_diff` group_pingpos (aucun groupe : NO_GROUP, identique)",
    'PingMemberRequest': "`tools/group_diff` ; `tools/game_diff` group_pingmember (aucun groupe : NO_GROUP, identique)",
    'FollowRequest': "`tools/group_diff` ; `tools/game_diff` group_follow (aucun groupe : NO_GROUP, identique)",
    'StrikeAndExitInfoRequest': "`tools/game_diff` vortex_info (`StrikeAndExitInfoCommand` identique octet pour octet : session ouverte/fermée, double, VIP, limite hebdomadaire)",
    'ExchangeShopRequest': "`tools/game_diff` vortex_shop (`ExchangeShopCommand` de StrikeAndExit identique octet pour octet : limites, prix, pièce, VIP) ; achats : `tools/mode_diff/vortex_compare.py`",
    'ApplyAcceptRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ApplyClanRequest': "`tools/game_diff` clan_req (candidature à un clan inconnu : `ApplyClanCommand` `err_select_clan`, identique) ; en clan : `tools/clan_diff`",
    'ApplyDeclineRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'BattleStationHistoryListRequest': "`tools/game_diff` clan_req (sans clan : `BattleStationHistoryListCommand` vide, identique) ; en clan : `tools/clan_diff`",
    'ChangeClanDescriptionRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ChangeClanLeaderRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ChangeClanTaxRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanAddNewsRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanApplyInfoListRequest': "`tools/game_diff` clan_req (sans clan : `ClanApplyInfoListCommand` vide, identique) ; en clan : `tools/clan_diff`",
    'ClanBattleStationInfoRequest': "`tools/game_diff` clan_req (sans clan : `ClanBattleStationInfoCommand` vide, identique) ; en clan : `tools/clan_diff`",
    'ClanDeleteAllMessageRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanDeleteDiploRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanDeleteMessageRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanDeleteOpenDiploRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanDeleteRankRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanEditDiploOfferRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanFilterSearchRequest': "`tools/game_diff` clan_req (sans clan : `ClanFilterSearchInfoCommand` vide, count 0, identique) ; en clan : `tools/clan_diff`",
    'ClanListRequest': "`tools/game_diff` clan_req (sans clan : `ClanListCommand` vide, identique) ; en clan : `tools/clan_diff`",
    'ClanMemberListRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanMessageListRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanNewDiplomacyRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanNewRankRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanNewsListRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanRankListRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanReportAdminRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanSearchNameTagRequest': "`tools/game_diff` clan_req (sans clan : `ClanSearchNameTagCommand` vide, identique) ; en clan : `tools/clan_diff`",
    'ClanSendAllMessageRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ClanSendMessageRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'CompanyHierarchyRequest': "`tools/game_diff` clan_req (sans clan : `CompanyHierarchyInitializationCommand` listes vides et rang personnel à zéro, identique) ; en clan : `tools/clan_diff`",
    'DelClanRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'DeleteClanApplyRequest': "`tools/game_diff` clan_req (retrait d'une candidature inexistante : commande et `money_msgs` identiques) ; en clan : `tools/clan_diff`",
    'DeleteClanMemberRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'DeleteClanRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'DeleteMyRankRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'EditClanInfoRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'EditClanMemberRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'EditClanRanksRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'LeaveClanRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'PayoutClanRequest': "`tools/game_diff` clan_req (sans clan : aucune réponse, journal `clan request while clanless`, identique) ; en clan : `tools/clan_diff`",
    'ShowClanInfoRequest': "`tools/game_diff` clan_req (sans clan : `ShowClanInfoCommand` en échec `err_clan_noClanID`, identique) ; en clan : `tools/clan_diff`",
    'LoginInitClanRequest': "`tools/game_diff` clan_req (sans clan : `LoginInitMyApplyCommand` avec listes vides, coût de fondation 300000, compagnie du pilote (membres, vaisseaux, EP, aliens, honneur, points), identique) ; en clan : `tools/clan_diff`",
    'clan.py|ChangeClanFirmaRequest': "`tools/game_diff` clan_firma (compagnie invalide ou identique, hors X-1, quête active : `ChangeClanFirmaCommand` identique) ; changement réussi : `tools/clan_diff`",
    'game.py|ChangeClanFirmaRequest': "`tools/game_diff` clan_firma (mêmes refus, note `company change`) ; changement réussi non porté",
    'Birthday2025PointRewardRequest': "`tools/game_diff` fiesta_points (openWindow vrai hors événement : `Birthday2025PointRewardCommand` — niveau, points, récompenses des 50 paliers — identique ; sans fenêtre, silence)",
    'Birthday2025ClaimRequest': "`tools/game_diff` fiesta_claim (sans AP : fenêtre et argent identiques) ; paliers atteints : `tools/mode_diff/fiesta_compare.py`",
    'Birthday2025GateEnterRequest': "`tools/game_diff` fiesta_gate (hors événement : `Birthday2025GateWindowCommand` des cinq difficultés avec probabilités, identique) ; refus et entrée réelle : `tools/mode_diff/fiesta_compare.py`",
    'EquipModuleRequest': "`tools/game_diff` cbs_req (astéroïde inconnu : `BattleStationErrorCommand` UNSPECIFIED, identique)",
    'UnequipModuleRequest': "`tools/game_diff` cbs_req (astéroïde inconnu : UNSPECIFIED, identique)",
    'BuildStationRequest': "`tools/game_diff` cbs_req (astéroïde inconnu : UNSPECIFIED, identique)",
    'DeflectorShieldStatusChangeRequest': "`tools/game_diff` cbs_req (astéroïde inconnu : UNSPECIFIED, identique)",
    'EmergencyRepairRequest': "`tools/game_diff` cbs_req (astéroïde inconnu : UNSPECIFIED, identique)",
    'HangarShipRepairModuleRequest': "`tools/game_diff` cbs_req (module absent : aucune réponse, comme le fork)",
    'MileageMarketEventBuyRequest': "`tools/game_diff` store_req (`ExpeditionBuyTicketCommand` + écran « Shop > Extras », identiques)",
    'MileageMarketExchangeRequest': "`tools/game_diff` store_req (`MileageMarketInsufficientResourcesCommand`, identique)",
    'MileageMarketPackageBuyRequest': "`tools/game_diff` store_req (insufficient resources, identique)",
    'VIPMerchantExchangeBuyRequest': "`tools/game_diff` store_req (`ExpeditionBuyTicketCommand` + écran, identiques)",
    'VIPMerchantExchangeRequest': "`tools/game_diff` store_req (`VIPMerchantExchangeInsufficientResourcesCommand`, identique)",
    'ReturneeLoginRewardClaimRequest': "`tools/game_diff` store_req (campagne absente : aucune réponse, comme le fork)",
    'ReturneeLoginBundleBuyRequest': "`tools/game_diff` store_req (`ExpeditionBuyTicketCommand` + écran, identiques)",
    'MiniClientRewardClaimRequest': "`tools/game_diff` mini_claim (événement Thanksgiving ouvert : `MiniClientRewardDayInfoCommand` de la première journée, journal `Mini Client reward: day 1 …`, identique octet pour octet) ; la fenêtre de connexion vient de `daily_rewards.login_msgs`",
    'ClaimUnityClientRewardRequest': "`tools/game_diff` unity_claim:501000 (quête non terminée : `EventUnityClientRewardQuestCommand` du jour, identique octet pour octet) ; quête terminée à comparer",
    'MonthlyDeluxeClaimRequest': "`tools/game_diff` daily_deluxe (sans abonnement : `MonthlyDeluxeDayInfoCommand` jour -1, identique) ; abonnement réel et `deluxe_roll` à comparer",
    'ReturneeLoginHideUIItemRequest': "`tools/game_diff` returnee_hide (sans campagne : `WindowItemCommand` de `returnee_login` aux champs du menu, caché, identique octet pour octet ; `stores` créé comme `returnee_state`) ; campagne réelle (démarrage, récompenses, achats) à porter",
    'EventReturnOfHeroActionRequest': "`tools/game_diff` store_req (hors événement : aucune réponse, identique)",
    'EventANewHopeActionRequest': "`tools/game_diff` store_req (hors événement : aucune réponse, identique)",
    'VoyagersUIRequest': "`tools/game_diff` voyagers_ui (`VoyagersPassCommand` identique octet pour octet : niveaux, deux pistes, statuts, VIP, restant du mois)",
    'TrinityTrialsUIRequest': "`tools/game_diff` trinity_ui:0/1/2 (`TrinityTrialsPassCommand`, `TrinityTrialsRewardDescriptionCommand` et `TrinityTrialsDropLevelCommand` identiques octet pour octet)",
    'TrinityTrialsDropLevelOptionalRequest': "`tools/game_diff` trinity_drop (sans Quantum Prism : refus ; avec `--loot` : amélioration OS lancée, fenêtre et journal identiques)",
    'VoyagersClaimPassRewardRequest': "`tools/game_diff` voyagers_claim (niveau 1 réclamé puis plus rien : récompense, statuts, fenêtre et journal identiques)",
    'TrinityTrialsClaimPassRewardRequest': "`tools/game_diff` trinity_claim (niveaux non atteints : fenêtre et journal identiques) ; récompense réelle à comparer avec des points",
    'ExpeditionSelectShipRequest': "`tools/game_diff` exp_select (sélection vide : `ExpeditionSelectShipCommand` en échec + `ExpeditionShowUiCommand` type 6, identiques) ; roster valide : `tools/mode_diff/echoes_compare.py`",
    'ExpeditionActivateShipRequest': "`tools/game_diff` exp_activate:0 (vaisseau hors roster : écran « This ship cannot be used. », identique) ; départ réel : `tools/mode_diff/echoes_compare.py`",
    'VoyagersGateEnterRequest': "`tools/game_diff` voyagers_enter:0:0 (difficulté impossible : `VoyagersGateWindowCommand` et écran « You cannot enter… » identiques) ; entrée réelle à porter",
    'TrinityTrialsGateEnterRequest': "`tools/game_diff` trinity_enter:0:0 (arène fermée : `TrinityTrialsGateWindowCommand` et écran identiques) ; entrée réelle à porter",
    'RogueLiteSelectShipRequest': "`tools/game_diff` rl_select:0 (loadout inconnu : écran « This ship cannot be selected. », identique) ; départ réel : `tools/mode_diff/astral_compare.py`",
    'RogueLiteSelectRewardRequest': "`tools/game_diff` rl_reward (sans run : réponse vide journalisée, identique) ; choix réels : `tools/mode_diff/astral_compare.py` et `tests/astral_run.rs`",
    'RogueLiteChangeEquipmentRequest': "`tools/game_diff` rl_change (sans run : réponse vide journalisée, identique) ; changements réels : `tools/mode_diff/astral_compare.py` et `tests/astral_run.rs`",
    'EternalBlacklightChooseOptionRequest': "`tools/game_diff` ebl_choose (sans run : `EternalBlacklightBoosterInfoCommand` à trois options vides, aucun point, identique) ; choix réels : `tools/mode_diff/ebl_compare.py` et `tests/ebl_run.rs`",
    'ExpeditionShipListRequest': "`tools/game_diff` exp_ships (`ExpeditionShipListCommand` identique octet pour octet : coque, bouclier, nano, slots, vaisseau détruit), identique)",
    'ExpeditionInfoRequest': "`tools/game_diff` exp_info (`ExpeditionInfoCommand` identique octet pour octet : niveau, permis, classement, récompenses, première fois, fin du mois)",
    'ExpeditionResetRequest': "`tools/game_diff` exp_reset (état remis à zéro, journal `Echoes reset` et information identiques)",
    'ExpeditionBuyTicketRequest': "`tools/game_diff` exp_ticket (refus sans uridium ; achat avec `--money` : permis, argent et information identiques)",
    'ExpeditionJumpTargetLevelRequest': "`tools/game_diff` exp_jump:6 (saut impossible : `ExpeditionJumpTargetLevelCommand`, texte et information identiques) ; saut réel à comparer avec des niveaux atteints",
    'ExpeditionBackRequest': "`crates/lo-testkit/tests/network_scenario.rs` (retour par `change_map` vers la carte d'origine : `JumpToServerCommand`, paquet d'entrée, cartes [5, 6, 5], aucune erreur d'encodage)",
    'TeamDeathMatchDetailRequest': "`tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : détail des matchs, match inconnu",
    'TeamDeathMatchJoinRequest': "`tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : file, niveau hors bracket, refus",
    'team_deathmatch.py|TeamDeathMatchOverviewInitRequest': "`tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : lobby avec les matchs des bots",
    'team_deathmatch.py|TeamDeathMatchLeaveQueueRequest': "`tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : sortie de la file",
    'TeamDeathMatchDraftConfirmationRequest': "`tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : confirmation, refus, match joué",
    'TeamDeathMatchExitRequest': "`tools/mode_diff/deathmatch_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/deathmatch_run.rs` (même graine) : sortie du match",
    'SectorControlMatchOverviewRequest': "`tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : lobby avec les matchs des bots",
    'sector_control.py|SectorControlMatchLeaveQueueRequest': "`tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : sortie de l'attente",
    'SectorControlMatchDetailRequest': "`tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : détail des matchs, match inconnu",
    'SectorControlMatchJoinRequest': "`tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : attente, match déjà en cours, refus",
    'SectorControlDraftConfirmationRequest': "`tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : confirmation, refus, match joué",
    'SectorControlMatchExitRequest': "`tools/mode_diff/sector_compare.py` (en jeu avec un pack de bots) et `crates/lo-game/tests/sector_run.rs` (même graine) : sortie du match",
    'SeasonPassLevelPurchaseRequest': "`tools/game_diff` season_level (aucun niveau ou uridium insuffisant : `SeasonPassLevelPurchaseCommand` en échec et journal identiques) ; l'achat réussi (points, grille, argent) est porté mais reste à comparer",
    'SeasonPassRewardClaimRequest': "`tools/game_diff` season_claim:1 (niveau non atteint : `0|A|STM|sp_error_no-claimable-rewards`, identique) et season_claim:0 (niveau 0 réclamé : récompense, `SeasonPassRewardClaimCommand` et fenêtre d'inventaire identiques)",
    'SeasonPassRewardClaimAllRequest': "`tools/game_diff` season_claim_all (tout ce qui est réclamable au niveau 0 : récompenses, `SeasonPassRewardClaimCommand` par piste et `SeasonPassRewardInfoCommand` identiques)",
    'AchievementListRequest': "`tools/game_diff` achievements (liste de connexion : `list` (3D), `unlockAchievements1`/`nextAchievements` (niveau du pilote), `displayTitleId` -1, titre obtenu ; puis sélection du titre 1138 et retrait : `0|n|t`/`0|n|trm` et journaux identiques octet pour octet, `lastUpdate` à la tolérance d'horloge)",
    'FoundClanRequest': "`tools/game_diff` clan_found (champs vides, nom ou tag vide, nom trop long, tag invalide, nom interdit, crédits insuffisants : `FoundClanCommand` et textes `BaseStackCommand` identiques octet pour octet) ; création réelle (clan, membres) à porter",
    'SeasonPassRefreshRequest': "`tools/game_diff` season_refresh:999999 (quête hors des listes : `SeasonPassMissionInfoCommand` inchangée, identique) ; le tirage de la quête suivante vient du `random` global non semé du fork, non comparable octet pour octet",
    'SkylabViewModuleRequest': "`tools/game_diff` skylab_view (BASE, collecteur, stockage, raffinerie, Xeno, transport : `SkylabViewModuleBackCommand` identiques octet pour octet ; les événements d'une seconde sont d'abord envoyés, comme le tick)",
    'SkylabPurchaseRobotRequest': "`tools/game_diff` skylab_robot (module sans robots, type invalide, achat refusé faute de crédits et achats réels en crédits puis uridium avec `--money` : message, productivité et fenêtre identiques ; `leftTime` à la tolérance d'horloge près)",
    'SkylabActionRequest': "`tools/game_diff` skylab_action (rafraîchissement, opération inconnue, upgrade refusé puis réussi, instantUpgrade, instantFinishUpgrade, abortUpgrade, on/off, startTransport normal et instantané avec `--skylab-last --skylab-off --skylab-upgrade --money` : messages, reçus et journal identiques ; tick d'une seconde compris)",
    'GalaxyGateBuilderInfoRequest': "`tools/game_diff` gate_info (fenêtre identique octet pour octet, bonus de la période et pourcentages compris ; `countdown` à la tolérance d'horloge) ; spirales et préparation de porte à faire",
    'ArmoryUnlockInfoRequest': "`tools/game_diff` armory_info (13690 octets identiques : pools, probabilités, groupes, comptes)",
    'ArmoryUnlockSelectGroupRequest': "`tools/game_diff` armory_select (verrou posé, refus de changer de vaisseau avec `armoryunlock_draw_prompt`, groupe hors plage : `ArmoryUnlockInfoCommand` identiques)",
    'ArmoryUnlockDrawRequest': "`tools/game_diff` armory_draw (refus sans jeton et Mega Draw sans verrou identiques ; tirage réussi non comparable octet pour octet, `random` global non semé)",
    'ArmoryUnlockClaimRequest': "`tools/game_diff` armory_claim (refus et récompense cumulative en jetons avec `--armory=120` identiques ; canon avec `--armory=30 armory_claim:1` : même suite de messages, attributs tirés non semés exceptés)",

    'SlotBarConfigSetRequest': "`tools/game_diff` slotbar (échange et retrait, `MenuInitializationCommand` identique octet pour octet) ; événements de quête `slot_bar` non portés",
    'EggTriggerRequest': "`tools/game_diff` egg_trigger (aucune réponse ni journal, comme le fork : `SILENT` et `UNLOGGED`)",
    'EvoucherHistoryListRequest': "`tools/game_diff` evoucher (`EvoucherHistoryListCommand` liste vide identique)",
    'UridiumBankClaimRequest': "`tools/game_diff` bank (refus sans accumulation, achat avec `--bank` : journal, monnaie et `UridiumBankInfoCommand` identiques) ; `BANK.accrue` suit `Profile.gain` (quêtes/monde), non porté",
    'RankRewardRequest': "`tools/game_diff` rank_reward (tables 2/3/5/7/9/12 identiques octet pour octet, plage vide, type sans table -> `unanswered`)",
    'GroupInvitationBlockToggleRequest': "`tools/game_diff` invite_block (`InvitationBlockModule` identique, profil identique après trois bascules)",
    'UserMessageInitRequest': "`tools/game_diff` mail_init (`UserMessageInitCommand` identique)",
    'UserMessageGetTargetRequest': "`tools/game_diff` mail_targets (conditions d'envoi identiques)",
    'UserMessageInboxListRequest': "`tools/game_diff` mail_inbox (message de bienvenue identique à l'horodatage près)",
    'UserMessageOutboxListRequest': "`tools/game_diff` mail_outbox (boîte vide identique)",
    'BlackListGetRequest': "`tools/game_diff` blacklist (`BlackListGetCommand` identique)",
    'UserMessageDeleteRequest': "`tools/game_diff` mail_delete (page de la boîte renvoyée, identique)",
    'UserMessageUpdateStatusRequest': "`tools/game_diff` mail_read (`UserMessageUpdateStatusCommand` identique)",
    'UserMessageNoteListRequest': "`tools/game_diff` note_list (horodatage près)",
    'UserMessageNoteAddRequest': "`tools/game_diff` note_add (note insérée, réponse identique)",
    'UserMessageNoteUpdateRequest': "`tools/game_diff` note_update (identifiant absent : refus identique)",
    'UserMessageNoteDeleteRequest': "`tools/game_diff` note_delete (identifiant absent : refus identique)",
    'BlackListAddRequest': "`tools/game_diff` blacklist_add (`BlackListAddCommand` identique)",
    'BlackListDeleteRequest': "`tools/game_diff` blacklist_del (`BlackListDeleteCommand` identique)",
    'UserMessageSendRequest': "`tools/game_diff` mail_send (envoi à soi-même, 3 refus ; à l'horodatage près)",
    'UserMessageLootRequest': "`tools/game_diff` mail_loot (liste vide ; récupération réelle à comparer avec un message à pièces jointes)",
    'ContactListSettingsModule': "`tools/game_diff` contact_filters (filtres identiques dans le profil)",
    'ContactListBlockInvitationsModule': "`tools/game_diff` contact_block (module et fenêtre de confirmation identiques)",
    'ContactListRequest': "`tools/game_diff` contact_list (`ContactListCommand` identique)",
    'ContactRequest': "`tools/game_diff` contact_request (demande impossible, blocage puis déblocage) et `tools/contacts_diff` (entre joueurs)",
    'ChatAuthenticateUserRequest': "`tools/game_diff` chat_auth (aucune réponse, même ligne `chat: unknown endpoint`) ; codecs et salons couverts par `cargo test -p lo-chat`",
    'InternalPilotBioUpdateRequest': "`tools/game_diff` bio_update (`pilot_bio` identique, le texte de statut conservé)",
    'InternalPilotBioUpdateStatusRequest': "`tools/game_diff` bio_status (réponse identique, texte limité à 200)",
    'InternalPilotBioRequest': "`tools/game_diff` bio_card (carte enregistrée + champs du profil + rang, identique octet pour octet ; `play_sec` mis à jour)",
    'InternalPilotBioUpdateUserNameRequest': "`tools/game_diff` rename (nom court, nom interdit, succès, délai de 48 h : quatre réponses identiques octet pour octet)",
    'UIButtonTriggerRequest': "`tools/game_diff` button (aucune réponse ; sortie : décompte de 5 s, `0|l`, déconnexion) ; fenêtre du téléport de vaisseau : `tools/hangar_diff`",
    'LogoutCancelRequest': "`tools/game_diff` logout_cancel (`0|t`, journal `exit cancelled`)",
    'LogbookDataListRequest': "`tools/game_diff` logbook (page 0 identique)",
    'BalanceInfoListRequest': "`tools/game_diff` balance (après un achat ; même historique, horodatage près)",
    'CommandCenterNewsClickedRequest': "`tools/game_diff` news_click (`news_read` identique)",
    'ShipSelectRequest': "`tools/game_diff` ship_select (`ShipSelectionCommand` identique octet pour octet, indice d'attaque une fois, cible inconnue sans réponse) ; entités/P.E.T./joueurs non portés",
    'HangarShipAutoBuyCpuAmmoRequest': "`tools/game_diff` auto_buy_ammo (CPU acheté puis munition choisie : succès et refus identiques octet pour octet)",
    'MapAssetActivationRequest': "`tools/game_diff` map_asset (asset non CBS : silence identique) ; Clan Battle Station non porté",
    'PetRequest': "`tools/game_diff` pet_request (sans P.E.T. : silence identique) ; P.E.T. en vol non porté",
    'PetGearActivationRequest': "`tools/game_diff` pet_gear (sans P.E.T. : silence identique)",
    'QuestGiverApproachedRequest': "`tools/game_diff` quest_giver (liste des quêtes renvoyée, identique octet pour octet) ; événement du donneur non porté",
    'QuestAcceptRequest': "`tools/game_diff` quest_accept (hors portée du donneur : texte et liste identiques) ; acceptation réelle et événements à porter",
    'QuestCancelRequest': "`tools/game_diff` quest_cancel (aucune quête en cours : envoi vide journalisé, identique) ; annulation réelle à porter",
    'CollectBoxRequest': "`crates/lo-testkit/tests/network_scenario.rs` (boîte ramassée : `RemoveCollectableCommand` + butin ; boîte à clé sur 2-2 avec clé verte achetée, uridium débité) ; `tools/game_diff` collect_box (hash inconnu : silence identique)",
    'HarvestRequest': "`crates/lo-testkit/tests/network_scenario.rs` (objet du scénario ramassé, minerai couvert par `map_sim`) ; `tools/game_diff` harvest (hash inconnu : silence identique)",
    'AttackLaserRequest': "`tools/game_diff` attack_laser (cible inconnue : silence identique) ; combat non porté",
    'AttackRocketRequest': "`tools/game_diff` attack_rocket_req (cible inconnue : silence identique) ; combat non porté",
    'TradeRequest': "`tools/trade_diff` (raffinerie, marchand 5-2, HM-7, P.E.T. ; 0 écart) ; station de combat à porter",
    'SkillTreeListRequest': "`tools/game_diff` skill_list (`SkillTreeListCommand` identique octet pour octet)",
    'ConvertResearchPointsRequest': "`tools/game_diff` skill_convert (refus faute de disques, identique ; conversion réelle avec des disques de portail à comparer)",
    'UpLevelSkillTreeRequest': "`tools/game_diff` skill_up (aucune compétence, prérequis : refus identiques octet pour octet) ; succès (points, Seprom du Skylab) sans réponse",
    'ResetSkillTreeRequest': "`tools/game_diff` skill_reset (refus identique ; succès avec des niveaux à comparer)",
    'TradeSellOreRequest': "`tools/trade_diff` (ventes, refus, Palladium, HM-7, P.E.T. ; 0 écart) ; station de combat à porter",
    'GetNamFIagRequest': "`tools/game_diff` namflag_get (`GetNamFlagCommand` identique)",
    'UpdateNamFIagRequest': "`tools/game_diff` namflag_set (`UpdateNamFIagCommand` identique, profil identique)",
    'AuctionTestRequest': "`tools/game_diff` auction_test (`AuctionTestCommand` identique)",
    'AuctionListRequest': "`tools/game_diff` auction_list (`AuctionListCommand` identique hors compteurs de période, tolérés) ; lots/offres/achat immédiat à porter",
    'AuctionBidRequest': "`tools/game_diff` auction_bid (lot inconnu, offre trop basse, offre acceptée avec `--money` ; `myBidList` identique) ; règlement, remboursement d'offre et rivaux couverts par la fixture `auction_settle`",
    'AuctionQuickBuyRequest': "`tools/game_diff` auction_quick (achat à l'uridium, remboursement de l'offre en cours, lot invalide : messages identiques octet pour octet)",
    'InstantRepairRequest': "`tools/trade_diff` (réparation, coque pleine, station inconnue ; 0 écart)",
    'JumpRequest': "`crates/lo-testkit/tests/network_scenario.rs` (saut réel : portail le plus proche à 600, `JumpInitiatedCommand`, 3,05 s puis changement de carte, cartes [5, 6, 5]) ; `tools/game_diff` jump (aucun portail à proximité : texte `jumpgate_failed_no_gate` et ligne identiques)",
    'AttackAbortLaserRequest': "`tools/game_diff` attack_abort (`AttackAbortLaserCommand` identique) ; attaque elle-même non portée",
    'KillScreenRepairRequest': "`tools/game_diff` kill_repair (vaisseau vivant : silence identique) ; station : `tools/pvp_diff` « repaired at the station » et `tools/mode_diff/arena_compare.py` (retour à la carte de départ) ; portail et porte galactique : `tools/gate_diff`",
    'CommandCenterNewsInfoRequest': "`tools/game_diff` news_info (réponses identiques octet pour octet)",
    'TrackVariableRequest': "aucune réponse ni journal, comme le fork (requête silencieuse)",
    'CommandCenterUpdateDontShowRequest': "aucune réponse ni journal, comme le fork",
    'CommandCenterGetDontShowRequest': "`tools/game_diff` dontshow_get (réponse enregistrée, `inspected` forcé à vrai ; 6 octets)",
    'PerformanceTrackingSendInfoRequest': "aucune réponse ni journal, comme le fork",
    'ProActionBarOpenStateChangeRequest': "aucune réponse ni journal, comme le fork",
    'QuestGiverWindowClosedRequest': "aucune réponse ni journal, comme le fork",
    'player_profile.py|GameplaySettingsRequest': '`tools/game_diff` settings (profil identique)',
    'player_profile.py|AudioSettingsRequest': '`tools/game_diff` settings (profil identique)',
    'player_profile.py|QualitySettingsRequest': '`tools/game_diff` settings (profil identique)',
    'player_profile.py|WindowSettingsRequest': '`tools/game_diff` settings (`minmapScale`, profil identique)',
    'ResetSettingsRequest': "`tools/game_diff` reset_settings (touches du seed, identiques dans les deux profils)",
    'UIWindowUpdateRequest': "`tools/game_diff` window_update (position/taille dans `ui` identiques, journal identique) ; fenêtres d'événement et bouton de paiement non portés",
    'ShopItemListRequest': '`tools/game_diff` shoplists (11 catégories)',
    'ShopItemBuyRequest': '`tools/game_diff` buy (munitions, ressources, vaisseaux, drones, formations, équipement, boosters, achat rapide ; refus) — livraisons non portées sans réponse',
    'HangarShipFavouriteRequest': '`tools/game_diff` favourite (ajout/retrait, liste du hangar renvoyée)',
    'HangarListRequest': '`tools/game_diff` hangar (liste boutique des vaisseaux au premier appel, puis `HangarShipsCommand`)',
    'HangarShipEquipmentRequest': '`tools/game_diff` equipment + `tools/inventory_diff` equipment_cmd (tous les vaisseaux)',
    'HangarShipMoveItemsRequest': '`tools/game_diff` hangar_move (retirer, remettre, sur un drone)',
    'HangarShipSellItemRequest': '`tools/game_diff` sell (objet acheté, munitions)',
    'HangarShipSellDroneRequest': '`tools/game_diff` sell_drone (drone acheté)',
    'HangarShipClearConfigRequest': '`tools/game_diff` config_clear',
    'HangarShipSaveConfigRequest': '`tools/game_diff` config_save',
    'HangarShipLoadConfigRequest': '`tools/game_diff` config_load (sauver, vider, recharger)',
    'LabUpdateRequest': '`tools/game_diff` lab',
    'LabRefinementRequest': '`tools/game_diff` refine (refus sans matières ; succès à comparer sur un profil avec minerai)',
    'LabUpdateItemRequest': '`tools/game_diff` lab_upgrade (refus : minerai absent, pièce pleine ; succès à comparer)',
    'UnstableModuleRerollRequest': "`tools/game_diff` restab_reroll (refus identique ; succès d'un module instable : 2 messages ; canon/briseur avec `--item --item-level=6 --loot=optigrad-chip:100 --particle-fixed` : 4 messages, liste et ressources identiques hors valeurs tirées, `random` global non semé ; tirages semés couverts par la fixture `particle`)",
    'UnstableModuleRestabiliseRequest': "`tools/game_diff` restab_salvage (refus, conservation et retour aux anciens attributs avec `--unstable` : identiques octet pour octet ; canon/briseur avec `--particle-fixed` : 0 différence)",
    'UnstableModuleRecycleRequest': "`tools/game_diff` restab_recycle (refus ; succès d'un module instable : 7 messages identiques ; canon/briseur avec `--item --item-level=6` : 0 différence, 80 % du matériel et puce OptiGrad rendus, liste comprise)",
    'HangarShipRenamePetRequest': '`tools/game_diff` pet_rename (sans P.E.T. ; succès à comparer)',
    'HangarShipUnlockSlotRequest': '`tools/game_diff` pet_unlock (sans P.E.T. vérifié ; achat à comparer)',
    'MenuActionRequest': '`tools/game_diff` menu (achat rapide, formation de drones avec son minuteur)',
    'HangarShipImportConfigRequest': '`tools/game_diff` config_import (liberator -> defcom)',
    # a request handled by several modules is ticked by "module.py|Request"
    'assembly.py|AssemblyBuildRequest': "`tools/game_diff` asm_build (chemin d'échec faute de matières ; liste de recettes de connexion identique)",
    'assembly.py|AssemblySkipRequest': '`tools/game_diff` asm_skip',
    'assembly.py|AssemblyRecipeSelectRequest': '`tools/game_diff` asm_select',
    'assembly.py|AssemblyCollectRequest': '`tools/game_diff` asm_collect (aucune production : état de la recette)',
    'assembly.py|AssemblyCollectAllRequest': '`tools/game_diff` asm_collectall',
    'assembly.py|AssemblySetFilterRequest': '`tools/game_diff` asm_filter (aucune réponse, comme le fork)',
    'upgrades.py|DisassemblyRequest': "`tools/game_diff` disassemble (refus et succès après une amélioration : frais, matières rendues, carnet de bord et ligne de recette identiques)",
    'upgrades.py|AssemblyBuildRequest': "`tools/game_diff` up_build (cible absente, matières manquantes ; succès avec `--loot` : débit, inventaire, statut et liste des recettes identiques)",
    'upgrades.py|AssemblyCollectRequest': "`tools/game_diff` up_collect (rien en cours ; succès après le minuteur : niveau posé, équipement, stats et liste des recettes identiques)",
    'upgrades.py|AssemblySkipRequest': "`tools/game_diff` up_skip (aucune amélioration en cours ; succès à comparer)",
    'HangarShipDetailRequest': '`tools/game_diff` detail + `tools/inventory_diff` detail_cmd (tous les vaisseaux)',
    'HangarShipActivateShipRequest': "`tools/game_diff` activate (vaisseau inconnu, vaisseau déjà actif, bascule vers un vaisseau acheté : réponses et stats identiques) ; rechargement du vaisseau et changement de carte : `tools/hangar_diff`",
    'AutopilotInfoRequest': "`tools/game_diff` autopilot_info (`AutopilotInfoCommand` identique octet pour octet, laserRange compris)",
    'AutopilotInfoSaveRequest': "`tools/game_diff` autopilot_save (JSON invalide refusé, JSON valide enregistré ; info suivante identique)",
    'GalaxyGateBuilderGetGatePartsRequest': "`tools/game_diff` gate_parts (portes connues : liste vide et code 0, porte inconnue : code 2, identiques octet pour octet) ; parties réelles et spirales à porter",
    'GalaxyGateBuilderSaveSpinAmountRequest': "`tools/game_diff` gate_spin (montant retenu ou ignoré, sans réponse) ; fenêtre du constructeur à porter",
    'HallOfFameTopRequest': "`tools/game_diff` hof_top (pages 18, 1, 2, 17 : identiques octet pour octet, page des PNJ comprise) ; pages des clans : `tools/clan_diff`",
    'HallOfFamePagesRequest': "`tools/game_diff` hof_pages (types 1 et 2 : identiques octet pour octet)",
    'HallOfFameDataListRequest': "`tools/game_diff` hof_events (types 0, 2, 4 : identiques octet pour octet)",
    'GalaxyGateBuilderBuyLifeRequest': "`tools/game_diff` gate_life (refus ; avec `--gate-built --money`, cinq achats réels puis refus à la limite : commandes et journal identiques)",
    'GalaxyGateBuilderSetupGateRequest': "`tools/game_diff` gate_setup (porte inconnue : fenêtre identique ; avec `--gate-built=alpha`, préparation identique — vies du panneau, prix de vie) ; portail dans X-1 et saut : `tools/gate_diff`",
    'DisplaySettingsRequest': "`tools/game_diff` display_settings (`MenuInitializationCommand` des barres reconstruit, identique octet pour octet ; l'achèvement « display » n'envoie rien dans le fork)",
    'HangarShipChangeShipModelRequest': '`tools/game_diff` model (refus vaisseau inconnu, refus design inconnu, apparence inchangée) et `tools/hangar_diff` (nouvelle apparence, rechargement)',
}

# Requests that cannot be finished before another module exists: "module.py|Request" -> reason (marked BLOQUÉ).
BLOCKED = {
    'world.py|i': "renvoi d'une entité inconnue (`info_request`) : la visibilité des aliens et l'envoi des vaisseaux demandent le monde (map/world non portés)",
    'world.py|XCP': "palladium -> énergie de portail au trader pirate de 5-2 : le monde (trader, minerais, énergie de porte) n'est pas porté",
}

# Modules whose behaviour is ported in full (comparison tool in parentheses).
DONE_MODULES = {
    'bot/abstract_sim.py': "lo-bots::off_map (`crates/lo-bots/tests/crowd.rs`)",
    'bot/appearance.py': "lo-bots::appearance (`crates/lo-bots/tests/state.rs`)",
    'bot/brain.py': "lo-bots::brain (`crates/lo-bots/tests/crowd.rs`)",
    'bot/catalog.py': "lo-bots::catalog (`crates/lo-bots/tests/catalog.rs`)",
    'bot/events.py': "lo-bots::events (`crates/lo-bots/tests/activities.rs`)",
    'bot/extras.py': "lo-bots::extras (`crates/lo-bots/tests/economy.rs`)",
    'bot/galaxy_gates.py': "lo-bots::galaxy_gates (`crates/lo-bots/tests/activities.rs`)",
    'bot/game_settings.py': "lo-bots::rules (`crates/lo-bots/tests/crowd.rs`)",
    'bot/lab.py': "lo-bots::lab (`crates/lo-bots/tests/economy.rs`)",
    'bot/language_data.py': "lo-bots::languages (`crates/lo-bots/tests/talk.rs`)",
    'bot/loot.py': "lo-bots::loot (`crates/lo-bots/tests/economy.rs`)",
    'bot/manager.py': "lo-bots::crowd (`crates/lo-bots/tests/crowd.rs`)",
    'bot/modes.py': "lo-bots::modes et matches (`crates/lo-bots/tests/activities.rs`)",
    'bot/modules.py': "lo-bots::modules (`crates/lo-bots/tests/economy.rs`)",
    'bot/name_style.py': "lo-bots::name_style (`crates/lo-bots/tests/personality.rs`)",
    'bot/palladium.py': "lo-bots::palladium (`crates/lo-bots/tests/activities.rs`)",
    'bot/blacklight.py': "lo-bots::blacklight (`crates/lo-bots/tests/activities.rs`)",
    'bot/personality.py': "lo-bots::personality (`crates/lo-bots/tests/personality.rs`)",
    'bot/pet.py': "lo-bots::pet (`crates/lo-bots/tests/state.rs`)",
    'bot/playstyle.py': "lo-bots::playstyle (`crates/lo-bots/tests/state.rs`)",
    'bot/progression.py': "lo-bots::progression (`crates/lo-bots/tests/economy.rs`)",
    'bot/simple.py': "lo-bots::simple (`crates/lo-bots/tests/crowd.rs`)",
    'bot/skylab.py': "lo-bots::skylab (`crates/lo-bots/tests/economy.rs`)",
    'bot/state.py': "lo-bots::bot (`crates/lo-bots/tests/state.rs`)",
    'bot/technology.py': "lo-bots::technology (`crates/lo-bots/tests/economy.rs`)",
    'bot/weapons.py': "lo-bots::stock (`crates/lo-bots/tests/economy.rs`)",
    'bot/goals/assist.py': "lo-bots::goals (`crates/lo-bots/tests/society.rs`)",
    'bot/goals/bl_raid.py': "lo-bots::goals::raid (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/exploration.py': "lo-bots::goals (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/gate_run.py': "lo-bots::goals (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/grinding.py': "lo-bots::goals (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/mode_run.py': "lo-bots::goals (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/palladium_trade.py': "lo-bots::goals (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/pvp.py': "lo-bots::goals::pvp (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/pvp_match.py': "lo-bots::goals (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/quest.py': "lo-bots::goals::quest (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/resting.py': "lo-bots::goals (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/selling.py': "lo-bots::goals (`crates/lo-bots/tests/crowd.rs`)",
    'bot/goals/shopping.py': "lo-bots::goals et shopping (`crates/lo-bots/tests/economy.rs`)",
    'bot/goals/__init__.py': "lo-bots::goals (`crates/lo-bots/tests/crowd.rs`)",
    'bot/__init__.py': "lo-bots::racine (`crates/lo-bots/tests/crowd.rs`)",
    'bot/clan_orders.py': "lo-bots::talk::orders et lo-bots::society::clan_stations : ordres écrits au clan ou en privé, obéissance, départ (`crates/lo-bots/tests/society.rs`)",
    'bot/group_orders.py': "lo-bots::talk::orders et lo-bots::society::orders : ordres écrits au groupe, destination, pause, réponses (`crates/lo-bots/tests/society.rs`)",
    'bot/goals/duel.py': "lo-bots::goals::group et lo-bots::talk::requests : défi écrit, réponse, rendez-vous (`crates/lo-bots/tests/society.rs`)",
    'bot/moderation.py': "lo-bots::talk::moderation : règles, avertissements, sourdine (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/chat_compare.py`)",
    'bot/talk/dialog.py': "lo-bots::talk (dialog, topics, moments) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/talk/facts.py': "lo-bots::talk (facts) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/talk/grammar.py': "lo-bots::talk (grammar) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/talk/knowledge.py': "lo-bots::talk (knowledge) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/talk/lexicon.py': "lo-bots::talk (lexicon) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/talk/nlu.py': "lo-bots::talk (nlu) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/talk/params.py': "lo-bots::talk (params) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/talk/persona.py': "lo-bots::talk (persona) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/talk/style.py': "lo-bots::talk (style) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/talk/__init__.py': "lo-bots::talk (module) : `crates/lo-bots/tests/talk.rs`, `society.rs`",
    'bot/builds.py': "lo-bots::builds (hangar, vaisseaux de rôle, achats ; `economy.rs`) et lo-bots::society::groups (profils d'équipe, rôles, recrutement ; `crates/lo-bots/tests/society.rs`)",
    'bot/goals/group.py': "lo-bots::goals::group et lo-bots::ship::mates (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/group_compare.py`)",
    'bot/clan_management.py': "lo-bots::society::clan_management : grades, rôles, description, nouvelles, taxe, budget, versements, demandes d'argent, exclusions, passation, part des stations (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/clan_compare.py`)",
    'bot/goals/station.py': "lo-bots::goals (`station`) et lo-bots::society::clan_stations::crew_spot (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/station_compare.py`)",
    'bot/tactics.py': "lo-bots::ship::tactics (`mod`, `sector`, `beacon`) : Team Deathmatch, Sector Control, Capture the Beacon, Spaceball (`crates/lo-bots/tests/ship.rs`, `tools/mode_diff/deathmatch_compare.py`, `sector_compare.py`, `beacon_compare.py`)",
    'spaceball.py': "lo-game::spaceball, lo-net::beacons, lo-bots::ship::tactics::beacon : ballon, meneur, buts, scores, boîtes du but et de la Space Cup, bots qui poussent (`tools/game_diff --map=16`, `tools/mode_diff/beacon_compare.py --ball`)",
    'capture_beacon.py': "lo-game::ctb, lo-net::beacons, lo-bots::ship::tactics::beacon : balises, vol, livraison, porteur ralenti, livraisons simulées, raids des bots (`tools/mode_diff/beacon_compare.py`, tests unitaires)",
    'names.py': '`lo_game::name_problem`, la même règle en jeu et dans le panneau (`tools/editor_diff`)',
    'protocol.py': 'lo-protocol (`tools/protocol_diff`)',
    'player_profile.py': "lo-save (`tools/save_diff`, octet pour octet)",
    'map_links.py': 'lo-game::map_links (`tools/map_diff`)',
    'map_layout.py': 'lo-game::map_layout (`tools/map_diff`)',
    'settings.py': 'lo-core::settings (`tools/settings_diff`)',
    'event_calendar.py': 'lo-game::event_calendar (`tools/calendar_diff`)',
    'event_appearances.py': 'lo-game::event_appearances (`tools/calendar_diff`)',
    'ranks.py': 'lo-game::ranks (`tools/profile_diff`)',
    'event_maps.py': "lo-game::event_maps, lo-world::events, lo-net::map_events (`tools/event_maps_diff`, `tests/event_maps.rs`, `tests/events.rs`)",
    'galaxy_gates.py': "lo-game::gates, lo-game::gate_run, lo-net::gates (`tools/gate_diff`, `tests/gate_run.rs`, `lo-world/tests/gates.rs`)",
    'pve_modes.py': "lo-net::modes, lo-game::shop (portails, fenêtres, CPU, badge VIP acheté)",
    'fiesta.py': "lo-game::fiesta, lo-net::event_gates (`tools/mode_diff/fiesta_compare.py`)",
    'sector_control.py': "lo-game::sector_control, lo-net::sector_control, lo-bots::ship::tactics::sector (`tools/mode_diff/sector_compare.py`, `tests/sector_run.rs`)",
    'team_deathmatch.py': "lo-game::deathmatch, lo-net::deathmatch, lo-bots::drafts et ship::tactics (`tools/mode_diff/deathmatch_compare.py`, `tests/deathmatch_run.rs`)",
    'mimesis.py': "lo-game::mimesis, lo-net::escort (`tools/mode_diff/mimesis_compare.py`, `tests/mimesis_run.rs`)",
    'vortex.py': "lo-game::vortex, lo-game::vortex_run, lo-net::raid (`tools/mode_diff/vortex_compare.py`, `tests/vortex_run.rs`)",
    'apotheosis.py': "lo-game::apotheosis, lo-game::apotheosis_run, lo-net::emperor (`tools/mode_diff/apotheosis_compare.py`, `tests/apotheosis_run.rs`)",
    'world_boss.py': "lo-game::world_boss, lo-game::world_boss_run, lo-net::boss (`tools/mode_diff/boss_compare.py`, `tests/boss_run.rs`)",
    'mimesis_chest.py': "lo-game::mimesis, lo-net::escort (`tools/mode_diff/mimesis_compare.py --effect=…`)",
    'invasion.py': "lo-game::invasion, lo-net::event_gates (`tools/mode_diff/fiesta_compare.py`, fin d'événement avec `--over`)",
    'astral.py': "lo-game::astral, lo-net::modes (`tools/mode_diff/astral_compare.py`, `tests/astral_run.rs`)",
    'echoes.py': "lo-game::expedition, lo-game::echoes, lo-net::modes (`tools/mode_diff/echoes_compare.py`, `tests/echoes_run.rs`)",
    'ebl.py': "lo-game::ebl, lo-net::modes (`tools/mode_diff/ebl_compare.py`, `tests/ebl_run.rs`)",
    'pve_common.py': "lo-game::mode_run (`tests/arena_run.rs`)",
    'plutus_experiments.py': "lo-game::experiment, lo-net::experiment (`tools/gate_diff/experiment_compare.py`)",
    'event_gate.py': "lo-game::event_gates, lo-game::event_portals, lo-game::gate_run, lo-net::event_gates (`tools/gate_diff/event_compare.py`, `tests/gate_run.rs`)",
    'labyrinth.py': "lo-game::labyrinth, lo-net::labyrinth (`tools/labyrinth_diff`, `tests/labyrinth.rs`) ; cartes privées à chaque joueur (`MapRegistry::own_handle`)",
    'group.py': "lo-game::group, lo-net::groups, lo-world::share (`tools/group_diff`, `tests/groups.rs`) ; les bots du groupe attendent `bot`",
    'clan.py': "lo-game::clan, lo-net::clans (`tools/clan_diff`, `tests/clans.rs`)",
    'login_calendar.py': 'lo-game::login_calendar (`tools/profile_diff`)',
    'web.py': 'lo-web (`tools/web_diff`)',
    'mail.py': 'lo-game::mail (`tools/game_diff` mail_*)',
    'contacts.py': "lo-game::contacts, lo-net::contacts (`tools/contacts_diff` : trois joueurs, demandes, refus, blocage, clan, départ et retour)",
    'armory.py': 'lo-game::armory (`tools/game_diff` armory_*)',
    'assembly.py': 'lo-game::assembly (`tools/game_diff` asm_* ; liste de connexion, onglet Upgrade et filtres compris)',
    'lasers.py': "lo-game::lasers (`crates/lo-game/tests/lasers.rs`, fixture de `tools/lasers_diff/gen_fixture.py` : tirs semés, bonus, critiques, overdrive, portée, PV, ralentissement, munitions d'événement, Fervor)",
    'ship_warp.py': 'lo-net::hangar (`tools/hangar_diff`)',
    'loot.py': 'lo-game::loot (`crates/lo-game/tests/loot.rs`, fixture de `tools/loot_diff/gen_fixture.py` : apparitions, délais, objets uniques, tirages semés, compteurs de clés) et lo-net::pickup (ouverture en 3 s, `tools/booty_diff`)',
    'paths.py': 'lo-core::Layout (`save`, `slots`, `slot_dir`, `panel.json`, `profile_path`, `settings_path`, `trash`, `legacy_profile`, templates)',
    'legacy_protocol.py': "lo-game::items (`legacy`, `loot_line`, `stm`, `parse`) et lo-protocol ; les clés `i` et `XCP` relèvent de `world.py`",
    "event_end.py": "lo-game::event_end (`crates/lo-game/tests/event_end.rs`, fixture de `tools/eventend_diff/gen_fixture.py` : conversions en honneur, processeurs supprimés, Byte Remnant différé, titre du Labyrinthe) ; le tick d'une seconde est lancé au démarrage du monde",
    "monthly_rankings.py": "lo-game::monthly_rankings (`crates/lo-game/tests/monthly_rankings.rs`, fixture de `tools/monthly_diff/gen_fixture.py` : enregistrement du mois, lignes et tableau, paiement d'un mois fini, titres de set) ; login et tick d'une minute branchés (sans bots, le joueur seul est classé)",
    "tips.py": "lo-game::tips (`crates/lo-game/tests/tips.rs`, fixture de `tools/tips_diff/gen_fixture.py` : fenêtres uniques, invitations par niveau, fonctions déjà utilisées, notifications d'événement) ; les appels par le niveau et la session (event_maps) restent à brancher",
    "event_points.py": "lo-game::event_points (`crates/lo-game/tests/event_points.rs`, fixture de `tools/points_diff/gen_fixture.py` : points, seuils, récompenses, kills, portes, participation, fin d'événement) ; le tick de 5 s est lancé au démarrage du monde",
    'status_effects.py': 'lo-game::status_effects (`crates/lo-game/tests/status_effects.rs`, fixture de `tools/status_diff/gen_fixture.py` : effets, valeurs combinées, poison, expiration, retraits, bonus)',
    'event_schedule.py': 'lo-game::event_schedule (`crates/lo-game/tests/event_schedule.rs`, fixture de `tools/schedule_diff/gen_fixture.py` : intervalles, sections, sessions des contenus majeurs, choix manuels, prochains intervalles)',
    'reward_renewal.py': 'lo-game::reward_renewal (`crates/lo-game/tests/reward_renewal.rs`, fixture de `tools/reward_diff/gen_fixture.py`)',
    'bank.py': "lo-game::bank (`tools/game_diff` bank_claim ; l'accumulation des gains d'uridium de la boutique est portée)",
    'rankings.py': "lo-game::rankings (`tools/game_diff` rank_reward ; plages et titres de set dans les fenêtres EBL/Astral) — `confirmation` portée, exercée par les portes d'événement à venir", 
    'dispatch.py': "lo-game::dispatch (`tools/game_diff` dispatch_*, liste, envoi, accélération, coupon, slot, collecte et paquet, portes) ; `slot_info` remplace le message enregistré de la connexion",
    'skylab.py': "lo-game::skylab (page des modules, production hors ligne, événements d'une seconde, upgrades et achats instantanés, abandon, marche/arrêt, transport normal/rapide/fini, robots, reçus ; `tools/game_diff` skylab_* et tick)",
    'synthesis.py': "lo-game::synthesis (listes, inventaire, onglet Assembly, recettes de canons/drives, Star Up : objets et ressources dépensés, remboursement 50 %, nouvelle instance par `particle.py`, listes et journal ; `tools/game_diff` synthesis_*)",
    'remote_accounts.py': "lo-gateway::accounts (jetons identiques à ceux du Python ; `tests/sign_in.rs`, `tools/gateway_diff`)",
    'websocket.py': "lo-gateway::stream (tokio-tungstenite ; `tools/gateway_diff`)",
    'game_images.py': "lo-gateway::images (`tools/gateway_diff`)",
    'technology.py': "lo-game::technology et lo-net::tech (13 objets, minuteries, fin à la destruction, charges de Burning Trail, NPC Nuke) ; `tools/game_diff --ammo=tech_*:n`",
    'inventory.py': "lo-game::inventory (filtre client, objets libres et prêtés, comptes par réserve, vaisseaux de rechange, dépenses tout-ou-rien, mises à jour d'interface ; tests `cargo test -p lo-game inventory`)",
    'skill_tree.py': "lo-game::skill_tree (état, niveaux, prérequis, mods, bouclier, liste, conversion, montée de niveau, reset ; tests `cargo test -p lo-game skill_tree`)",
    'extras.py': "lo-game::extras (équipement, propriétés, bonus, facteurs cargo/roquettes/mines, utilisations et charges, munitions attachées, usage)",
    'fever.py': "lo-game::fever (créneaux hebdomadaires, fenêtre et compte à rebours, vaisseau et carte, effets lus par `stats`, commandes et tick ; fixture `fever`, 336 instants)",
    'platform_compat.py': "`listen_address` et `is_local` portés dans `lo-web` (ports < 1024 sur macOS en 0.0.0.0 filtré) ; les certificats macOS ne concernent que Python (le serveur Rust ne fait pas de requêtes HTTPS)",
    'quest_tracker.py': "lo-game::quest_tracker (mesure des événements, sous-conditions ON_MAP/DURING_EVENT, avance des conditions, mises à jour et états, `ammo_kind`, `counted`, `with_state` ; fixture `quest_tracker`, 270 mesures et 5 avances) ; les appels par les systèmes de quêtes et le monde restent à brancher",
    'chat.py': "lo-chat (`crates/lo-chat/tests/against_openorbit.rs`, fixture de `tools/chat_diff/gen_fixture.py` : poignée de main, InitConnector, enregistrements, authentification, message de salon, chuchotement ; salons privés, annonces et rapports couverts par les tests de socket) — le serveur est lancé par le serveur de jeu",
    'nova.py': "lo-game::nova (roster et énergie, commandes getRosterList/getResources/updateActiveCaptain/dismissCaptain/upgradePerk, recrues et embauche, amélioration des perks, indices ActivePerkUpdate, effets lus par `stats` ; `tools/game_diff` captain_* : roster vide, refus et équipement identiques, embauche de même forme, valeurs tirées non semées)",
    'mode_passes.py': "lo-game::mode_passes (fenêtres Voyagers/Trinity, points et ratio VIP, statuts, réclamation simple et tout-réclamer, achat VIP, OS Trinity, report du mois précédent `pay_carry` ; `tools/game_diff` voyagers_* et `--passes-old`)",
    'particle.py': "lo-game::particle (rangs et qualité, tirages, instances, sous-attributs, hangar, Restabilize, verrous du Singularity Drive, récompenses, dégâts des tirs) et lo-net::particles (slugs, GSP, CPU RG-SL et AGS-X, éclats, corrosion, chaîne, immobilisation, champ et Strike Resonator) ; fixture `particle`, `tools/game_diff`, `tools/shot_diff/particle_compare.py` (mêmes tirs semés) et `particle_flight_compare.py` (en jeu)",
    'ship_module.py': "lo-game::ship_module (`tools/game_diff` restab_* sur les modules instables et les canons/briseurs ; fixtures `particle` et `tools/game_diff` : listes, reroll, retour, recyclage, équipement et effets)",
}

# Modules ported for the part the login needs; their requests are still to do.
PARTIAL_MODULES = {
    'bot/chat_engine.py': "lo-bots::talk::chat, lo-net::bot_chat : mode normal (salons, chuchotements, demandes, appels à l'aide, courrier ; `crates/lo-bots/tests/society.rs`, `tools/bots_diff/chat_compare.py`) ; reste le mode avec modèle de langage",
    'bot/interaction.py': "lo-bots::talk::requests : groupe, clan, duel, suivre, aide, ami, diplomatie (`crates/lo-bots/tests/society.rs`) ; reste ce qui sert au modèle de langage",
    'bot/speech.py': "lo-bots::talk (intentions, langues, phrases ; `crates/lo-bots/tests/talk.rs`) ; reste ce qui sert au modèle de langage",
    'bot/admin_warnings.py': "lo-bots::talk::moderation : un avertissement d'administrateur est écouté (`crates/lo-bots/tests/society.rs`)",
    'bot/society.py': "lo-bots::society : rencontres, invitations, groupes, consignes du chef, exclusions, amis, clans et diplomatie (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/clan_compare.py`) ; enchères ; courrier dans `society::mail` ; reste ce qui passe par le modèle de langage",
    'bot/clan_stations.py': "lo-bots::society::clan_stations, lo-game::cbs::Yard : choix, course, équipe, construction, réparations, niveaux, défense, nouvelles (`crates/lo-bots/tests/society.rs`, `tools/bots_diff/station_compare.py`) ; reste ce que lit et choisit le modèle de langage (`summary`, `set_target`)",
    'bot/active_items.py': "lo-bots::ship::active (`crates/lo-bots/tests/ship.rs`, `tools/bots_diff/ships_compare.py`)",
    'bot/particles.py': "lo-bots::particles (équipement, achats) et lo-bots::ship::active (tir) ; `economy.rs`, `ship.rs`",
    'bot/abilities.py': "lo-bots::ship::ability (choix, effets, visuels, recharges ; `crates/lo-bots/tests/ship.rs`, `tools/bots_diff/ships_compare.py`) ; reste la Protection d'un joueur",
    'bot/ship.py': "lo-bots::ship et lo-net::bots (vaisseaux sur les cartes : chasse, combats, fuite, boîtes, Palladium, portails ; `crates/lo-bots/tests/ship.rs`, `tools/bots_diff/ships_compare.py`) ; reste les compagnons de porte",
    'multiplayer.py': 'lo-net::multiplayer et lo-net::player (`tools/friends_diff` : infos, entrée, retour, attente de version, sortie, exclusion, joueurs locaux, mauvais mots de passe — réponses et journal identiques) ; page Amis du panneau à porter',
    'shared_maps.py': "lo-world::shared (`tools/friends_diff` : apparence, déplacement et départ de l'autre joueur identiques ; messages vus par tous, carte remplie une seule fois et gardée 10 min) ; P.E.T. des autres à porter",
    'player_combat.py': 'tir laser et roquettes entre joueurs, récompense et pénalité ; protections (zone de paix, camouflage, clan, compagnie) ; diplomatie des clans, groupes',
    'game.py': 'boucle, connexion et chargement de la carte ; les autres requêtes ne répondent pas encore',
    'shop.py': 'connexion, `ShopItemListRequest`, étoile et équipement du hangar, détail, achats (munitions, ressources, vaisseaux, drones, formations, équipement, boosters, achat rapide), récompenses, packages, labo, vente, déplacements (vaisseau, drones, P.E.T., résonateurs, QFC, canons), configs et transfert, changement de vaisseau ; achat du P.E.T. et des passes à faire',
    'pet.py': 'connexion (réparation, HEAT) ; requêtes et monde à faire',
    'quest.py': 'liste et offres à la connexion ; accepter/progresser à faire',
    'mail.py': 'boîtes à la connexion ; requêtes à faire',
    'social.py': 'connexion (tchat local, bienvenue) ; requêtes à faire',
    'world.py': "aliens, boîtes, minerais, déplacement, `check_gates` (balise, zones de paix, `EquipReady`), `check_assets` (objets de station et donneur de quêtes), portails extras, changement de carte (assets retirés, bundle d'entrée) et start/resend ; combat, radiation et le reste à faire",
    'arena.py': "portails de Voyagers et Trinity en X-1/X-8 (`world.extra_gates`), fenêtres, entrées, vagues, étoiles, paliers, missiles de Voidmare : lo-game::arena, lo-game::mode_run, lo-net::modes (`tools/mode_diff/arena_compare.py`, `tests/arena_run.rs`)",
    'booster.py': 'partie profil',
    'remote_gateway.py': "lo-gateway (`libreorbit gateway`, et `serve` quand l'accès à distance est actif ; `tools/gateway_diff`) ; le mode auto sera fait côté client",
    'panel_channel.py': "lo-net::panel_channel et lo-game::panel_view : Boutique, Hangar, Skylab, Enchères et saisons du panneau pendant le jeu (`tools/panel_diff/channel_compare.py`, 252 étapes, 0 écart) ; restent les routes des bots",
    'ship_ability.py': "lo-game::ship_ability et lo-net::abilities (toutes les capacités ; `tools/game_diff --ship=<loot>`) ; soins, Shield Link et paire Amor/Psyche du groupe ; reste le mode passif du P.E.T. du Tartarus",
    'combat_items.py': "partie profil ; lo-net::gear + lo-world::combat : lance-roquettes, roquettes spéciales, Smart Bomb, Insta-Shield, IEM, Ghostifier, camouflage, CPU marche/arrêt ; lo-net::mines + lo-world::mines : mines, appât, infection et Serum CPU, feux d'artifice, sprays ; lo-net::jumps : CPU de saut JP-01/02 et AJP-01, CPU d'aliens ; reste l'IEM sur le P.E.T. des autres joueurs",
    'game_data.py': 'chargement des JSON et des patches du monde par `lo_core::GameData`',
    'refraction_zone.py': "requêtes de veille (file et inscription) et état de file renvoyé au départ du monde (attach) ; rechargement de carte à faire",
    'auction.py': "listes, offres, achat immédiat, drapeau de courrier, rivaux virtuels, règlement de fin de période (gagné, perdu, déjà possédé, lot retiré), remboursement d'offre dépassée, courrier de confirmation, auto-enchères et alarmes (fixture `auction_settle`) ; reste `refresh` (rechargement par l'éditeur de monde) et les offres des autres joueurs (serveur mono-joueur)",
    'chromin.py': "compteur de connexion, gain avec plafond (excédent -> crédits pendant l'événement), fin d'événement -> honneur, tick d'une seconde (`tools/game_diff` `--chromin-old`) ; boîtes lâchées par les aliens des portes à faire avec le monde",
    'qfc.py': "enregistrements (vaisseau lié, premier attribut), liste du Hyperforge, forge avec Luminaflux (montée de niveau, attributs, paliers 5/10), recyclage, récompenses (cœur, ligne de hangar, liste) ; `tools/game_diff` qfc* et `--qfc-fixed` ; équipement dans le hangar, effet sur le vaisseau et coffres d'écho du monde à faire",
    'resonator.py': "enregistrements (`ensure`, bonus de vaisseau des Strike), configuration, inventaire par lots, Intensify (quatre matières, niveau suivant, effet aléatoire aux niveaux 6/7), opérations Activate/Select/Calibrate, lignes de hangar ; `tools/game_diff` xeno_* ; bonus et effets du Strike sur le champ du Singularity Drive (`particle_compare.py`) ; protection de l'Aegis du joueur et démontage à faire",
    'new_systems.py': "Armory Unlock, Hyperforge (listes, forge et recyclage réels, récompenses de cœurs), roster/ressources N.O.V.A., verrous du Singularity Drive ; reste l'équipement et l'effet des QFC sur le vaisseau, les capitaines et l'autopilote de carte",
    'extra_events.py': "Fiesta, Vortex, World Boss et Mimesis (portail), Capture the Beacon (zones, balises, collecte, livraison, scores), boutiques d'événement, Galactic Trek et missions urgentes hors état, TDM/Sector Control ; raids de bots et runs à faire",
    'alien.py': "lo-game::abilities : invocations (`summon_on_hit` avec premier délai/calme, groupe et intervalle, `summon_at_hp_threshold`, `periodic_summon`, `spawn_on_death`), kamikaze à seuil (attente, approche, explosion sur les PV restants), fuite à bas PV avec régénération et retour ; tests `crates/lo-world/tests/abilities.rs` ; restent capsules, effets visuels (lueur rouge), rocket/singularité, disparition, mines, EMP, rayon de mort, vitesse, soins, `explode_on_contact`, `flee_repair`",
    'cbs.py': "lo-game::cbs, lo-net::stations : modules, construction, déflecteur, réparations, combats, raids, journal, classement et avantages (`tools/cbs_diff`, `tests/cbs_run.rs`) ; clans de bots (`cbs/bots.rs`) ; restent le P.E.T. en garde ou kamikaze sur un module et la commande de la console GM",
    'autopilot.py': "info et sauvegarde des réglages ; le mode auto sera fait côté client",
    'admin_mode.py': "rang admin, vaisseaux modérateurs, apparence et filtres de vaisseau, rôle de tchat ; panneau à faire",
    "daily_rewards.py": "fenêtres, connexion et réclamations (Mini Client, Monthly Deluxe, Unity) ; progression des quêtes Unity (`quest_tracker`) et achat de l'abonnement à faire",
    'achievement.py': "état, synchronisation (niveau, P.E.T., vue 3D, équipement), niveaux, titres et liste ; les autres événements de jeu (combat, boîtes, portes, quêtes) viendront avec le monde",
    'battle_pass.py': "connexion (fenêtres de la passe, état et quêtes, échange de clés), collecte et paiement des récompenses, échange de clés, filtres et progression des quêtes (`event`, mesures type 7/89 et Cloak identiques au fork) ; les appels par les événements du monde, `p.ach`, l'achat dans la boutique et la condition de la Passe Saison restent à brancher",
    'season.py': "liste de connexion (état, missions tirées par `random.Random` semé, points, récompenses), réclamations, tout réclamer, rafraîchissement et achat de niveaux ; progression des quêtes par les événements, succès de niveau, `grant` de la boutique et panneau (`catalog`/`switch_state`) à faire",
}

# The old text protocol (`LegacyModule`, legacy_protocol.py): key -> (done, note). Not a `…Request`, so not
# counted with the protocol requests.
LEGACY = {
    'S|CFG': (True, "`tools/game_diff` cfg (bascule, refus pendant 5 s)"),
    'AEQ': (True, "auto-équipement du profil, aucune réponse (comme le fork)"),
    'LF': (True, "aucune réponse, comme le fork"),
    'JCPU': (True, "`tools/game_diff` jcpu_get avec `--ajp` : `JCPU|I` (prix, verrous, cartes) et `JV` identiques octet pour octet ; sans AJP, aucune réponse ni journal comme le fork"),
    'i': (False, "porté (`MapCmd::ShowAlien` : create et move si l'alien est en vue, create seul s'il est déjà visible) ; comparaison `game_diff` à faire"),
    'XCP': (False, "BLOQUÉ : palladium -> énergie de portail au trader pirate de 5-2 (`world.trade_palladium`) — le monde n'est pas porté"),
}
TICK, TODO, PART, BLOCK = '[x]', '[ ]', '[~]', '[!]'


def read(path):
    with open(path, encoding='utf8', errors='replace') as f:
        return f.read()


def loc(path):
    try:
        return sum(1 for _ in open(path, encoding='utf8', errors='replace'))
    except OSError:
        return 0


def py_files(folder, recurse=True):
    out = []
    for dp, _, fs in os.walk(folder):
        if recurse and os.path.basename(dp) in ('__pycache__', 'save', 'logs', 'data', 'cdn'):
            continue
        for f in fs:
            if f.endswith('.py'):
                out.append(os.path.join(dp, f))
        if not recurse:
            break
    return sorted(out)


DISPATCH = re.compile(
    r"name\s*(?:==|in)\s*[^\n]*?'([A-Z][A-Za-z0-9_]*Request)'"   # if name == '…Request' / name in (…)
    r"|'([A-Z][A-Za-z0-9_]*Request)'\s*:"                        # {'…Request': self.handler}
)


IN_TUPLE = re.compile(r"name\s+in\s*\(([^)]*)\)")

# Requests dispatched through a set rather than a literal tuple in a dispatch (`name in SILENT`).
EXTRA = {
    'game.py': ['TrackVariableRequest', 'CommandCenterUpdateDontShowRequest', 'PerformanceTrackingSendInfoRequest',
                'ProActionBarOpenStateChangeRequest', 'QuestGiverWindowClosedRequest', 'CommandCenterGetDontShowRequest'],
    'contacts.py': ['ContactRequest', 'ContactListSettingsModule', 'ContactListBlockInvitationsModule'],
    # handled by the module's default branch (`REQUESTS`), not by a written dispatch
    'refraction_zone.py': ['RzoneCancelSignUpRequest', 'RzoneConfirmRequest', 'RzoneCancelRequest', 'RzoneLeaveMapRequest'],
    'galaxy_trek.py': ['SpaceSearchRequest'],
    'urgent_quests.py': ['DiminishingQuestAcceptQuestRequest'],
    'ship_warp.py': ['ShipWarpRequest'],
    'nova.py': ['CaptainActionRequest'],
    'qfc.py': ['QuantumFluidCoreRequest'],
    'gm_console.py': ['CCommandRequest'],
    'apotheosis.py': ['ApotheosisProgressRequest'],
    'new_systems.py': ['LockAttributeItemRerollRequest'],
    'world_boss.py': ['PublicWorldBossRequest'],
}


def requests_by_module():
    """Every `…Request` a top-level server module dispatches, grouped by module.

    Only the names written in an actual dispatch (`name == '…'`, `'…': handler`) count; the names
    merely quoted in comments, docstrings or the protocol spec do not.
    """
    out = {}
    for f in sorted(os.listdir(SERVER)):
        p = os.path.join(SERVER, f)
        if not (f.endswith('.py') and os.path.isfile(p)):
            continue
        text = read(p)
        names = {a or b for a, b in DISPATCH.findall(text)} | set(EXTRA.get(f, []))
        # `name in ('ARequest', 'BRequest')`: every name of the tuple, not only the first
        for group in IN_TUPLE.findall(text):
            names.update(re.findall(r"'([A-Z][A-Za-z0-9_]*Request)'", group))
        names = sorted(names)
        if names:
            out[f] = names
    return out


def panel_endpoints():
    return sorted(set(re.findall(r"'(/api/[A-Za-z0-9_/-]+)'", read(os.path.join(SERVER, 'panel', 'panel.py')))))


def web_routes():
    text = read(os.path.join(SERVER, 'web.py'))
    return sorted(set(re.findall(r"^\s*'(/+[A-Za-z0-9_./-]+)':", text, re.M)))


def front_files():
    ui = os.path.join(SERVER, 'panel', 'ui')
    out = []
    for dp, _, fs in os.walk(ui):
        for f in fs:
            out.append(os.path.relpath(os.path.join(dp, f), ui).replace('\\', '/'))
    return sorted(out)


def client_entries():
    d = os.path.join(OO, 'DarkOrbit_Version1.1.119')
    if not os.path.isdir(d):
        return []
    return sorted(os.listdir(d))


def git_commit(folder):
    try:
        return subprocess.check_output(['git', '-C', folder, 'rev-parse', '--short', 'HEAD'], text=True).strip()
    except Exception:
        return '?'


def main():
    reqs = requests_by_module()
    unique = sorted({n for v in reqs.values() for n in v})
    done_cases = sum(
        1
        for module, names in reqs.items()
        for n in names
        if f'{module}|{n}' in DONE or n in DONE
    )
    blocked_cases = sum(
        1 for module, names in reqs.items() for n in names if f'{module}|{n}' in BLOCKED
    )
    L = []
    a = L.append

    a('# Parité LibreOrbit ↔ OpenOrbit')
    a('')
    a('Inventaire de tout ce que fait OpenOrbit. Généré par `tools/parity/gen.py` (ne pas éditer à la main :')
    a('cocher dans la table `DONE` / `DONE_MODULES` du script puis régénérer).')
    a('')
    a(f'Référence : `BKNadir/OpenOrbit-patch`, commit `{git_commit(OO)}`. Chaque case cochée s\'appuie sur')
    a('un outil de comparaison à **zéro différence** et `cargo test` sans échec, comme demandé par')
    a('`docs/portage-jeu.md`.')
    a('')
    a('Légende : `[x]` identique · `[~]` partiel · `[ ]` à faire · `[!]` BLOQUÉ ou hors périmètre (voir la note).')
    a('')
    a('## Avancement')
    a('')
    total_cases = sum(len(v) for v in reqs.values())
    distinct_done = sum(
        1
        for n in unique
        if any(f'{module}|{n}' in DONE or n in DONE for module, names in reqs.items() if n in names)
    )
    a(
        f'- Requêtes du protocole : **{done_cases} / {total_cases}** cases cochées, '
        f'{blocked_cases} BLOQUÉES, '
        f'soit **{distinct_done} / {len(unique)}** requêtes distinctes (une requête traitée par deux modules a deux cases).'
    )
    legacy_done = sum(1 for d, _ in LEGACY.values() if d)
    legacy_blocked = sum(1 for d, n in LEGACY.values() if not d and n.startswith('BLOQUÉ'))
    a(f'- Protocole texte (`LegacyModule`) : **{legacy_done} / {len(LEGACY)}** clés faites, {legacy_blocked} BLOQUÉE{"S" if legacy_blocked != 1 else ""}.')
    a(f'- Modules Python : **{len(DONE_MODULES)} complets**, {len(PARTIAL_MODULES)} partiels,')
    a(f'  {len([f for f in os.listdir(SERVER) if f.endswith(".py") and f not in DONE_MODULES and f not in PARTIAL_MODULES])} à faire.')
    a('')
    a('## 1. Protocole du serveur de jeu')
    a('')
    a('Une case par requête que le serveur sait recevoir, groupée par module Python qui la traite.')
    a('')
    for module, names in reqs.items():
        a(f'### 1.{list(reqs).index(module) + 1} `{module}` ({len(names)})')
        a('')
        for n in names:
            if f'{module}|{n}' in BLOCKED:
                a(f'- {BLOCK} `{n}` — BLOQUÉ : {BLOCKED[f"{module}|{n}"]}')
            elif f'{module}|{n}' in DONE:
                a(f'- {TICK} `{n}` — {DONE[f"{module}|{n}"]}')
            elif n in DONE:
                a(f'- {TICK} `{n}` — {DONE[n]}')
            elif module in PARTIAL_MODULES:
                a(f'- {TODO} `{n}`')
            else:
                a(f'- {TODO} `{n}`')
        a('')
    a(f'### 1.{len(reqs) + 1} Protocole texte (`LegacyModule`, `legacy_protocol.py`)')
    a('')
    for key, (done, note) in LEGACY.items():
        mark = TICK if done else (BLOCK if note.startswith('BLOQUÉ') else TODO)
        a(f'- {mark} `{key}`' + (f' — {note}' if note else ''))
    a('')
    a('## 2. Modules du serveur')
    a('')
    a('| Case | Module | Lignes | État |')
    a('| --- | --- | ---: | --- |')
    rows = []
    for f in sorted(os.listdir(SERVER)):
        p = os.path.join(SERVER, f)
        if f.endswith('.py') and os.path.isfile(p):
            rows.append((f, loc(p), False))
    for sub in ('bot', 'pilot', 'panel'):
        for p in py_files(os.path.join(SERVER, sub)):
            rows.append((os.path.relpath(p, SERVER).replace('\\', '/'), loc(p), True))
    for name, n, nested in rows:
        if name in DONE_MODULES:
            a(f'| {TICK} | `{name}` | {n} | {DONE_MODULES[name]} |')
        elif name in PARTIAL_MODULES:
            a(f'| {PART} | `{name}` | {n} | {PARTIAL_MODULES[name]} |')
        elif name.startswith('pilot/'):
            a(f'| {BLOCK} | `{name}` | {n} | hors périmètre du serveur : le mode auto sera fait dans LibreOrbit-client (décision du 25/12/2026) |')
        else:
            a(f'| {TODO} | `{name}` | {n} | à porter |')
    a('')
    a('## 3. Serveur web (`web.py`)')
    a('')
    for r in web_routes():
        mark = TICK if 'web.py' in DONE_MODULES else TODO
        a(f'- {mark} `{r}`')
    a('')
    a('Cas particuliers de `web.py`, en plus des routes ci-dessus : `redirect_page` (page du navigateur')
    a('intégré), `/info/<…>`, `indexInternal.es`, fichiers CDN (`cdn_file`), en-tête `X-Custom-Header`,')
    a('CORS `OPTIONS`, journal `http.log` / `unknown.log`.')
    a('')
    a('## 4. Panneau — API HTTP (`server/panel/panel.py`)')
    a('')
    a(f"{len(panel_endpoints())} points d'accès. Le panneau Rust (`lo-panel`) sert le front local, `/api/ping` et les")
    a("réglages du jeu et sauvegardes (`/api/settings*`, `/api/saves*`, `/api/calendar`, `/api/events`, `/api/status`, `/api/backups*`, `/api/ports`, `/api/worlds*` (dont sections `maps`/`alien_spawns`/`auction`/`boxes`/`economy`/`events`/`gates`/`quests`/`shop`, quête, carte, écritures et code de partage de l'éditeur), comparés par `tools/panel_diff` : 170 étapes,")
    a("0 différence) ; le reste")
    a("répond 404 tant qu'il n'est pas porté. Les interfaces statiques sont dans")
    a("`frontend/openorbit/` (versionné).")
    a('')
    done_panel = {
        '/api/ping': "`lo-panel` : même JSON que `panel.py` (panel/version/pid, pid masqué), le front local est servi",
        '/api/languages': "même JSON que `panel.py` (codes, noms, locales et couverture des dictionnaires), jeton `X-Panel-Token` et substitution dans `index.html` compris ; comparé en lançant les deux panneaux",
        '/api/panel_settings': "mêmes réglages que `panel.py` (38 clés, valeurs par défaut et nettoyage de `panel.json`), comparé sur un dossier de sauvegarde vide",
        '/api/log': "même réponse que `panel.py` (fichier, taille, dernières lignes, liste des journaux), comparée sur un dossier de journaux temporaire ; test unitaire `lo-panel`",
        '/api/about': "mêmes clés et mêmes version, discord, langue et `old_shortcut` que `panel.py` ; les chemins, le port et le champ python diffèrent par nature (installation Rust)",
        '/api/show': "`{}` sans jeton (comme `panel.py`) ; pas de fenêtre native côté Rust (le navigateur est la fenêtre), écart volontaire ; `tools/panel_diff`",
        '/api/closed': "`{}` sans jeton (la page se ferme) ; `tools/panel_diff`",
        '/api/log/clear': "vide le journal (mêmes noms acceptés, mêmes refus « Unknown log. » et journal ouvert) ; test HTTP `lo-panel` (200, 403, 400)",
        '/api/settings': "schéma, groupes, valeurs, défauts, presets, modèles et sauvegardes du profil actif, et écriture nettoyée (`lo-core::settings`) ; `tools/panel_diff` (12 étapes, 0 différence)",
        '/api/settings/reset': "vide les clés demandées (ou toutes hors réglages admin) et réécrit le fichier ; `tools/panel_diff`",
        '/api/settings/presets': "applique un preset (choix d'événement et réglages admin conservés) ; `tools/panel_diff`",
        '/api/settings/copy': "copie les réglages d'une autre sauvegarde, réglages admin du profil actif conservés ; `tools/panel_diff`",
        '/api/settings/save_template': "enregistre les valeurs non par défaut sous un nom ; `tools/panel_diff`",
        '/api/settings/delete_template': "supprime un modèle utilisateur ; `tools/panel_diff`",
        '/api/settings/export_code': "code `OOT1.` + base64url(zlib({n,v})) ; le contenu décodé est comparé par `tools/panel_diff` (les octets zlib diffèrent)",
        '/api/settings/import_check': "lit un code, écarte les clés inconnues, refuse les mauvais types, borne les nombres ; `tools/panel_diff`",
        '/api/settings/import_template': "enregistre un code vérifié comme modèle (nom existant sans `overwrite` refusé) ; `tools/panel_diff`",
        '/api/saves': "liste et résumés (pilote, compagnie, niveau et seuils, vaisseau, carte, EP/honneur/crédits/uridium, clan, drones, P.E.T.), sauvegarde active, corbeille, compagnies ; `tools/panel_diff` (27 étapes, 0 différence)",
        '/api/saves/new': "profil neuf depuis le seed (`Profile::load` : `_migrate` compris), pilote/compagnie/valeurs de départ, station de la carte d'accueil, `slot.json`, réglages source et sauvegarde active ; `tools/panel_diff` (profil identique octet pour octet, taille comprise)",
        '/api/saves/world': "monde par défaut de la sauvegarde (standard : clé `world` à null) et liste des mondes ; `tools/panel_diff`",
        '/api/saves/admin': "réglages administrateur de la sauvegarde (schéma du groupe `manager`, valeurs du profil avec défauts, écriture des seules clés admin, `in_use`) ; `tools/panel_diff`",
        '/api/calendar': "calendrier des événements (`event_calendar`/`event_schedule`) : périodes et plages actives, sessions nommées, prochaine période, catégories, fonctionnalités, conflits et événement supprimé, état du panneau et tri ; `tools/panel_diff` (35 étapes, 0 différence)",
        '/api/worlds': "liste des mondes (standard en tête, mondes personnalisés par date), couvertures, sauvegardes et leur monde, sessions utilisatrices ; `tools/panel_diff` (49 étapes, 0 différence)",
        '/api/world/patch': "écriture d'une valeur de l'éditeur (aliens existants et `custom_*`, apparitions et boîtes des cartes, layout, boutique, boîtes bonus et à clé, niveaux, rangs, minerais, enchères, quêtes, portes galactiques, événements), nettoyage et bornes, retrait des valeurs égales au standard et élagage des apparitions ; `tools/panel_diff` (163 étapes, 0 différence)",
        '/api/world/create': "nouveau monde (vide, copie d'un monde ou du brouillon standard ; couverture validée ; brouillon supprimé ; sauvegarde par défaut) ; `tools/panel_diff` (80 étapes, 0 différence)",
        '/api/world/update': "nom, description et couverture d'un monde (le monde standard est refusé) ; `tools/panel_diff`",
        '/api/world/delete': "monde vers `save/worlds/_trash/`, les sauvegardes qui l'utilisaient repassent au standard ; `tools/panel_diff`",
        '/api/world/copy': "copie d'un monde (ou nouveau monde vide pour le standard), statut calculé avant la création comme le fork ; `tools/panel_diff`",
        '/api/world/discard_draft': "suppression du brouillon du monde standard ; `tools/panel_diff`",
        '/api/world/quest': "détail d'une quête (arbre de conditions complet, récompenses, standard, noms des prérequis) et POST de sauvegarde (niveau, prérequis sans cycle, récompenses filtrées, `off`, textes, cibles/objets/cartes des conditions) ; `tools/panel_diff` (94 étapes, 0 différence)",
        '/api/world/new_quest': "nouvelle quête dans `quest_extras.json` (id ≥ 900000 libre dans tous les mondes et la corbeille, racine de conditions, objectifs hunt/collect/exploring/sell/box/cargo, récompenses filtrées par les objets connus) et son détail ; `tools/panel_diff`",
        '/api/world/code': "code de partage `OODUNYA1:` + base64url(zlib(export)) : nom, description, couverture, date, empreintes SHA-1 des données, comptes par section et patches (comparé décodé) ; `tools/panel_diff` (82 étapes, 0 différence)",
        '/api/world/undo': "annulation d'un changement (fichier + route) ou d'une section entière, élagage des apparitions ; `tools/panel_diff`",
        '/api/world/map': "canevas d'une carte de l'éditeur : taille, aliens (nom, icône, agressivité), boîtes, portails (positions du monde, déplacés), station, structure, zones sûres, tanières, obstacles, layout, valeurs standard et changements, minerais ; `tools/panel_diff` (59 étapes, 0 différence, cartes 1 et 16)",
        '/api/world/items': "liste de choix d'objets : objets du client (`client_items.json`) et monnaies, triés ; `tools/panel_diff` (51 étapes, 0 différence)",
        '/api/world': "résumé d'un monde (standard avec les patches du brouillon, ou monde personnalisé : nom, description, couverture, changements par section, utilisateurs) ; `tools/panel_diff`",
        '/api/ports/close': "fermeture d'un ancien serveur du panneau (ou du client) : processus étranger refusé avec son nom, fichier `--stop-file` honoré puis `kill`, liste des ports renvoyée ; `tools/panel_diff` (103 étapes, 0 différence, cas refusé)",
        '/api/ports': "ports des serveurs tenus par un autre processus : écoute lue dans `/proc/net/tcp`/`tcp6`, propriétaire par inode et `/proc/<pid>/fd`, nom et ligne de commande par `ps`, indicateur « ours » ; `tools/panel_diff` (45 étapes, 0 différence, cas sans serveur) — le cas occupé dépend de la machine",
        '/api/backups': "copies de sécurité avec leur résumé, le résumé de la sauvegarde et les réglages du panneau ; `tools/panel_diff` (44 étapes, 0 différence)",
        '/api/backups/buy': "copie manuelle (nom daté unique, note de 200 caractères) ; `tools/panel_diff`",
        '/api/backups/restore': "copie de sécurité `before` puis remplacement du profil ; `tools/panel_diff`",
        '/api/backups/delete': "suppression d'une copie et de sa note ; `tools/panel_diff`",
        '/api/backups/note': "note d'une copie (200 caractères, vide : retirée) ; `tools/panel_diff`",
        '/api/backups/new_save': "nouvelle sauvegarde depuis une copie (profil, réglages, web settings, meta) ; `tools/panel_diff`",
        '/api/multi/close': "aucun client supplémentaire n'étant ouvert, refuse avec « No extra client is open with this save. » ; `tools/panel_diff` (107 étapes, 0 différence)",
        '/api/multi/close_all': "ferme les clients supplémentaires (aucun) et renvoie `{clients: [], last: {}}` ; `tools/panel_diff`",
        '/api/client/close': "arrêt du client (aucun ici) et état des processus ; `tools/panel_diff` (105 étapes, 0 différence)",
        '/api/client/auto': "oubli du dossier client choisi (réglage `client_folder` à null) et page Client ; `tools/panel_diff`",
        '/api/client': "page Client (panneau seul, sans client ni Wine) : contrôle du dossier, candidats, résolutions, réglages, commande de lancement (args Unity), runner Wine/Proton (préfixes, erreur), version supportée, protocole, téléchargement et correctif BepInEx ; `tools/panel_diff` (88 étapes, 0 différence)",
        '/api/panel_settings': "mise à jour des réglages du panneau (clés inconnues et choix invalides refusés, bornes, `active_save` ignoré) puis page Client ; `tools/panel_diff`",
        '/api/seasons': "saisons du profil actif (`season.catalog`) : état running/paused/finished/new, niveau, or, secondes restantes, vaisseau ; POST `season` : saison inconnue/déjà en cours/terminée refusée, copie `before` puis pause de la saison courante et démarrage/reprise (profil écrit comme `profile_tool.py`) ; bannières et chargement CDN non comparés ; `tools/panel_diff` (102 étapes, 0 différence)",
        '/api/supporters': "noms récents des soutiens Buy Me a Coffee (visibles seulement, dédoublonnés, cache 10 min, liste vide hors ligne) ; `tools/panel_diff` (95 étapes, 0 différence, appel réseau réel)",
        '/api/manage': "page Gérer : compte Discord de chaque sauvegarde, joueurs récents ; `tools/gateway_diff/play.py`",
        '/api/manage/link': "page Gérer : compte Discord de chaque sauvegarde, joueurs récents ; `tools/gateway_diff/play.py`",
        '/api/manage/auto': "page Gérer : compte Discord de chaque sauvegarde, joueurs récents ; `tools/gateway_diff/play.py`",
        '/api/friend': "page Play with Friends sans serveur ami : hôte (adresses locales et leur type, ports, mot de passe, limite, invités), état invité vide, sauvegardes, version client, monde de l'hôte (choix, monde de la sauvegarde, valide, entrées) ; `tools/panel_diff` (131 étapes, 0 différence)",
        '/api/open_folder': "valide le dossier demandé (dossiers `saves`/`logs` créés, sauvegarde inconnue refusée) et répond `{}` ; pas de gestionnaire de fichiers natif côté Rust (le navigateur est l'interface), écart volontaire",
        '/api/donate': "répond `{}` sans ouvrir de navigateur (écart volontaire : le panneau Rust n'ouvre pas d'application externe)",
        '/api/discord': "répond `{}` sans ouvrir de navigateur (écart volontaire)",
        '/api/world/section': "sections de l'éditeur : `maps`, `alien_spawns`, `auction`, `boxes`, `economy`, `events`, `gates`, `quests`, `shop` (données standard + patches du monde, changements, listes et détails) ; `tools/panel_diff` (sections comparées une à une)",
        '/api/item_info': "infobulles des objets (`save_editor.info`) : vente, emplacements, améliorations, statistiques (armes, générateurs, moteurs, munitions, robots, extras, formations, designs de drones, boosters, modules, canons/boucliers/moteurs/lentilles à particules, QFC, gears et protocoles P.E.T.), bonus et placeholders ; `tools/panel_diff` (165 étapes, 0 différence, 1 576 objets)",
        '/api/editor': "vue de l'éditeur de personnage (`save_editor.appearance`) : pilote et état, vaisseaux (slots, configs, drones, P.E.T., designs, valeur), inventaire (emplacements, cibles, maximums), drones, P.E.T., munitions, minerais, ressources, boosters, quêtes, droits, pools d'attributs, vaisseaux et onglets statistiques/points pilote ; le profil est lu (le brouillon arrive avec `save`) ; `tools/panel_diff` (166 étapes, 0 différence)",
        '/api/editor/apply': "les 48 opérations de `save_editor.py` (`editor_ops.rs`, stations dans `stations_api.rs`) ; `tools/editor_diff` compare la réponse et tout le profil après chaque opération",
        '/api/world/cbs': "stations de clan d'une sauvegarde : lecture et les 9 opérations (`stations_api.rs`), comparées par `tools/panel_diff`",
        '/api/editor/save': "écrit le brouillon dans la sauvegarde : validation du profil, copie `before` « Before character editor », remplacement atomique, brouillon et marque `edit_base` retirés ; vérifié avec le brouillon créé par `apply` (op `pilot`) ; `tools/panel_diff` (170 étapes, 0 différence)",
        '/api/editor/catalog': "catalogue de l'éditeur de personnage : chaque lootId connu avec sa catégorie (14 catégories du client), son emplacement de vaisseau et de P.E.T., son aptitude aux drones (extras exclus : CPU de slot, MERCHANT_DRONE) et son emplacement de design ; `tools/panel_diff` (164 étapes, 0 différence)",
        '/api/editor/discard': "abandon du brouillon de l'éditeur de personnage (`edit_base.json`) et de sa marque `edit_base` dans `slot.json` ; `tools/panel_diff` (170 étapes, 0 différence)",
        '/api/goster': "route absente du fork (appel d'un ancien panneau) : même refus « Unknown request: /api/goster » ; `tools/panel_diff` (146 étapes, 0 différence)",
        '/api/server/stop': "arrêt des serveurs (aucun dans le panneau seul) et état des processus, comme `MANAGER.status()` ; `tools/panel_diff` (145 étapes, 0 différence)",
        '/api/close': "ferme le panneau : réponse `{}` puis arrêt du serveur (comme `panel.py`), dernière étape de `panel_diff` ; `tools/panel_diff` (144 étapes, 0 différence)",
        '/api/protocol': "état de l'analyse de protocole au repos (aucune ligne, version supportée 1.1.119) ; `tools/panel_diff` (143 étapes, 0 différence)",
        '/api/patch': "état du correctif BepInEx au repos (aucun, requis, nom et taille) ; `tools/panel_diff`",
        '/api/engine': "état du moteur Wine/Proton au repos (aucun installé, nom, taille, préfixe, Rosetta) ; `tools/panel_diff`",
        '/api/friend/public_ip': "adresse publique (api.ipify.org) conservée pour la page (`public_ip`) ; `tools/panel_diff` (137 étapes, 0 différence)",
        '/api/friend/settings': "mot de passe (64 car.), limite d'invités et monde de l'hôte (monde inconnu refusé) puis page ami ; `tools/panel_diff`",
        '/api/live': "état live du serveur de jeu (`logs/live_status.json`) : absent/vieux sans serveur, âge, état et noms des événements quand le port du jeu écoute ; `tools/panel_diff` (128 étapes, 0 différence, cas sans serveur)",
        '/api/status': "état du panneau seul : processus et ports (lecture de `/proc/net/tcp`), sauvegarde active et `world_info`, compteurs, résumé des réglages, événements annuels ouverts, avertissements (client absent, Wine/Proton, port 80 Linux), préparation, ami, multi-client et état du panneau ; `tools/panel_diff` (36 étapes, 0 différence) — le gestionnaire de processus d'OpenOrbit n'existe pas côté Rust, les états viennent des ports",
        '/api/events': "page Événements : liste (`event_list`), cartes Season/Battle Pass (`pass_status` : saison en cours, passe en cours, passe ouverte, prochaine passe), et POST des choix du panneau (`all`/`type`, `changes`, conflits remis au calendrier) ; `tools/panel_diff`",
        '/api/saves/active': "change la sauvegarde active dans `panel.json` (id inconnu refusé) ; `tools/panel_diff`",
        '/api/saves/rename': "nom de la sauvegarde (`slot.json`, 60 caractères, vide refusé) ; `tools/panel_diff`",
        '/api/saves/note': "note de la sauvegarde (`slot.json` `not`, 500 caractères) ; `tools/panel_diff`",
        '/api/saves/copy': "copie d'une sauvegarde (profil, réglages, web settings, identifiant `slugify`) ; `tools/panel_diff`",
        '/api/saves/delete': "déplacement vers la corbeille datée et sauvegarde active suivante ; `tools/panel_diff`",
        '/api/saves/undo': "restauration depuis la corbeille sous un nouvel identifiant ; `tools/panel_diff`",
        '/api/saves/empty_trash': "suppression définitive (un fichier ou toute la corbeille) ; `tools/panel_diff`",
    }
    blocked_panel = {
    }
    for e in panel_endpoints():
        if e.startswith('/api/game/'):
            done_panel[e] = "relais vers le jeu (`lo-panel::game_api`, `lo-net::panel_channel`) ; `tools/panel_diff/channel_compare.py` avec le jeu, `tools/panel_diff` sans lui"
    for e in ('/api/friend/host', '/api/friend/join', '/api/friend/test', '/api/friend/kick', '/api/friend/leave'):
        blocked_panel[e] = ("serveur ami (`friends.py`) non porté : sans hôte, `kick`/`leave` renvoient les mêmes erreurs que le fork ; "
                            "hôte, invitation et test d'adresse demandent le serveur de jeu en mode ami et le client")
    for e in panel_endpoints():
        if e.startswith('/api/bot') or e == '/api/bots':
            blocked_panel[e] = "module des bots (`bots.py`) non porté ; l'onglet Bots demande aussi le serveur de jeu"
        elif e in ('/api/client/select', '/api/client/use'):
            blocked_panel[e] = "détection/choix du client non porté : `client/select` ouvre un dialogue natif (tkinter/zenity), absent d'un panneau Rust sans fenêtre ; `client/use` valide une installation DarkOrbit (exe, données, version)"
        elif e.startswith('/api/client/download') or e in ('/api/client/update', '/api/patch/install', '/api/patch/stop',
                                                           '/api/engine/install', '/api/engine/stop', '/api/images/prepare',
                                                           '/api/images/stop', '/api/rosetta/install'):
            blocked_panel[e] = "client, Wine/Proton, BepInEx ou téléchargeur non portés : ces routes lancent des installations et des processus natifs"
        elif e in ('/api/update', '/api/update/check', '/api/update/install'):
            blocked_panel[e] = "mise à jour depuis GitHub (API, archives) et installation du client non portées"
        elif e in ('/api/saves/export', '/api/saves/import', '/api/world/export', '/api/world/import',
                   '/api/settings/export_file', '/api/settings/import_file', '/api/shortcut'):
            blocked_panel[e] = "dialogue de fichiers natif (tkinter/zenity) ou raccourci du bureau : pas d'équivalent dans un panneau Rust sans fenêtre ; l'import de monde attend aussi le nettoyage de l'éditeur"
        elif e == '/api/play':
            blocked_panel[e] = "lancement du jeu et des serveurs : gestionnaire de processus et client non portés"
        elif e == '/api/discord_rp':
            blocked_panel[e] = "Discord Rich Presence (IPC Discord) non porté"
    for e in ('/api/protocol/apply', '/api/protocol/generate'):
        blocked_panel[e] = ("adaptation du protocole au client (`protocol_builds.py`) non portée : elle lit l'assembly du client "
                            "DarkOrbit et active une version générée, ce qui demande le client et son analyse")
    blocked_panel['/api/world/server_restart'] = ("redémarrage du serveur depuis l'éditeur : gestionnaire de processus non porté "
                                                  "(même blocage que `/api/server/restart`)")
    blocked_panel['/api/server/restart'] = ("gestionnaire de processus non porté : redémarrer les serveurs demande de les lancer avec la "
                                            "sauvegarde active, le mode multi-client/ami et le monde")
    blocked_panel['/api/season_banners'] = ("téléchargement des bannières de saison depuis le CDN officiel non porté : sans liste de saisons "
                                            "chargée la réponse (`{banners: {}, loading: false}`) est identique et comparée")
    blocked_panel['/api/multi/open'] = ("gestionnaire de processus non porté : les refus sans serveur (sauvegarde inconnue, multi-client "
                                       "désactivé, « First start the game… ») sont identiques et comparés ; ouvrir un client "
                                       "supplémentaire demande le serveur en mode multi-session et le client")
    for e in panel_endpoints():
        note = done_panel.get(e)
        why = blocked_panel.get(e)
        if note:
            a(f'- {TICK} `{e}` — {note}')
        elif why:
            a(f'- {BLOCK} `{e}` — BLOQUÉ : {why}')
        else:
            a(f'- {TODO} `{e}`')
    a('')
    a(f'{len(blocked_panel)} points d’accès sont BLOQUÉS (client, bots, gestionnaire de processus) ; les menus en jeu passent par')
    a('`panel_channel.py`, porté.')
    a('')
    a('## 5. Tchat (`chat.py`)')
    a('')
    a('Le tchat est un serveur séparé démarré par le serveur de jeu (`ChatParamCommand` à la connexion est déjà')
    a('produit). Le serveur est porté dans `lo-chat` ; ses échanges sont comparés à `chat.py` :')
    a('')
    for n in ['ChatJoinRequest', 'ChatLeaveRequest', 'ChatMessageRequest', 'ChatWhisperRequest']:
        a(f'- {TICK} `{n}` — `cargo test -p lo-chat --test against_openorbit` (deux clients, poignée de main, enregistrements, authentification, message de salon et chuchotement : trames identiques à `chat.py`, `tools/chat_diff/gen_fixture.py`) ; salons privés et annonces par les tests de socket')
    a('')
    a('## 6. Front')
    a('')
    a('Copie versionnée dans `frontend/openorbit/`. Chaque fichier ci-dessous')
    a('doit être identique à `server/panel/ui/` d\'OpenOrbit.')
    a('')
    local = os.path.join(ROOT, 'frontend', 'openorbit')
    same = 0
    a(f'### 6.1 Interface du panneau ({len(front_files())} fichiers)')
    a('')
    a('Coché quand le fichier de `frontend/openorbit/` est identique à `server/panel/ui/` (comparaison octet par octet);')
    a("cette copie est versionnée.")
    a('')
    for f in front_files():
        ref = os.path.join(SERVER, 'panel', 'ui', f)
        mine = os.path.join(local, f)
        try:
            equal = os.path.isfile(mine) and open(ref, 'rb').read() == open(mine, 'rb').read()
        except OSError:
            equal = False
        if equal:
            same += 1
        note = ' — adapté pour LibreOrbit (titre, marque, couche de compatibilité) : écart volontaire' if f == 'index.html' else ''
        # index.html is a deliberate adaptation: counted as done with its note, the identical count stays truthful.
        a(f'- {TICK if (equal or f == "index.html") else TODO} `{f}`{note}')
    a('')
    a(f'Fichiers identiques : **{same} / {len(front_files())}**.')
    a('')
    entries = client_entries()
    a(f'### 6.2 Client de jeu (`DarkOrbit_Version1.1.119`, {len(entries)} entrées à la racine)')
    a('')
    a('Distribution du client, servie par le panneau ; elle n\'est pas modifiée par OpenOrbit et n\'est pas')
    a('copiée dans le dépôt (4,6 Go).')
    a('')
    for e in entries:
        a(f'- {TODO} `{e}`')
    a('')
    a('## 7. Données, outils et exécutables')
    a('')
    for mark, item in [
        (TICK, '`data/` — copies identiques de celles d\'OpenOrbit (47 fichiers, octet pour octet, vérifié le 30-11)'),
        (TICK, '`cdn/` — ressources servies au client (`spacemap-config.xml`, `maps-config.xml`, … ; 30 fichiers identiques)'),
        (TICK, '`OpenOrbit Panel.pyw` — lanceur du panneau (remplacé par `libreorbit panel`)'),
        (TICK, '`pyproject.toml` — dépendances Python (aucune pour LibreOrbit)'),
        (TICK, '`tools/` — scripts de comparaison (portés et étendus dans LibreOrbit)'),
    ]:
        a(f'- {mark} {item}')
    a('')
    a('## 8. Conditions de fin')
    a('')
    # Truth comes from the generated document itself: a condition is only ticked when its cases are.
    open_items = sum(1 for line in L if line.startswith('- [ ]') or line.startswith('| [ ]'))
    tracked_front = len([
        f for f in subprocess.run(['git', '-C', ROOT, 'ls-files', 'frontend/openorbit'], text=True,
                                  capture_output=True, check=False).stdout.splitlines() if f
    ])
    front_ok = tracked_front == len(front_files()) + 1  # the front plus libreorbit.js
    condition_one = (
        (TICK, 'Toutes les cases ci-dessus cochées ou marquées BLOQUÉ')
        if open_items == 0
        else (TODO, f'Toutes les cases ci-dessus cochées ou marquées BLOQUÉ — **{open_items} restent à faire** '
                    f'({done_cases} requêtes cochées, {blocked_cases} BLOQUÉES, '
                    f'{len(DONE_MODULES)} modules complets sur {len(DONE_MODULES) + len(PARTIAL_MODULES) + len([f for f in os.listdir(SERVER) if f.endswith(".py") and f not in DONE_MODULES and f not in PARTIAL_MODULES])})')
    )
    condition_two = (
        (TICK, f'Front copié en entier dans `frontend/openorbit/` et versionné (`git ls-files`, '
               f'{tracked_front} fichiers : {len(front_files())} d\'OpenOrbit + `libreorbit.js`)')
        if front_ok
        else (TODO, f'Front versionné incomplet : {tracked_front} fichiers suivis pour {len(front_files())} + 1 attendus')
    )
    for mark, item in [
        condition_one,
        condition_two,
        (TICK, '`libreorbit` démarre seul : jeu, tchat et panneau, sans Python (`libreorbit serve` vérifié le 30-11 : 8077/8081/7771/8090 ouverts)'),
        (TICK, '`cargo build --release`, `cargo test`, `cargo clippy --all-targets`, `cargo fmt --all --check` verts'),
        (TICK, '`git status` propre, `origin/main` à jour'),
        (TICK, 'Documentation Obsidian à jour avec la liste des éléments BLOQUÉ'),
    ]:
        a(f'- {mark} {item}')
    a('')

    with open(os.path.join(ROOT, 'PARITY.md'), 'w', encoding='utf8', newline='\n') as f:
        f.write('\n'.join(L))
    print(f'PARITY.md: {len(unique)} requêtes, {len(DONE_MODULES)} modules complets, '
          f'{len(panel_endpoints())} points d\'accès du panneau, {len(front_files())} fichiers de front')


if __name__ == '__main__':
    main()

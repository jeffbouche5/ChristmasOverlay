# Noël Overlay v1.2 (Rust — GPU DirectComposition + Entités animées)

Overlay de Noël natif Windows 10/11 en Rust, 100 % GPU (Direct3D 11 + Direct2D + DirectComposition) :
- **Suivi fluide & zéro allocation GPU par frame** (triple buffering `FLIP_DISCARD`, latence max = 1 frame, suivi 1000 Hz au déplacement).
- **7 petites entités animées** qui apparaissent de temps en temps sur le bord des fenêtres, marchent, sautent, font des emotes et réagissent quand tu secoues une fenêtre :
  1. **Père Noël** (barbe, bonnet, hotte/étincelles dorées)
  2. **Renne (Rudolph)** (bois, écharpe de Noël, nez rouge lumineux qui s'illumine au saut)
  3. **Lutin** (bonnet pointu à grelot doré, collants rayés, sauts énergiques)
  4. **Yéti** (fourrure blanche/glace, petites cornes, écharpe rouge, gros sauts avec nuages de neige à l'atterrissage)
  5. **Schtroumpf** (peau bleue, bonnet phrygien blanc, écharpe festive, bonds joyeux)
  6. **Jack Skellington** (*L'Étrange Noël de Monsieur Jack* — crâne au sourire cousu, costume rayé, nœud papillon chauve-souris, bonnet Sandy Claws)
  7. **Nami** (*One Piece* — cheveux roux, tenue d'hiver festive + bonnet, Clima-Tact qui déclenche des éclairs/étoiles météo en sautant)
- **Menu dans la barre des tâches** (clic gauche ou droit sur l'icône sapin près de l'horloge) :
  - Activer/désactiver les entités
  - Sous-menu **« Faire apparaître... »** pour invoquer immédiatement n'importe quel personnage (ou un aléatoire) !

## Compiler & lancer

Double-clique simplement sur **`build.bat`** (il ferme l'ancienne instance, compile `noel_overlay.exe` et le lance).

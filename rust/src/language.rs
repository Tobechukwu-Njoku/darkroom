//! Interface language is part of the page URL, independent of visitor state.
use serde_json::Value;

#[derive(Debug)]
pub(crate) struct Language {
    pub code: &'static str,
    pub name: &'static str,
    pub switch_label: &'static str,
    pub skip: &'static str,
    pub home: &'static str,
    pub galleries: &'static str,
    pub gallery: &'static str,
    pub open_nav: &'static str,
    pub close_nav: &'static str,
    pub sitemap: &'static str,
    pub about: &'static str,
    pub close_about: &'static str,
    pub portrait: &'static str,
    pub contact: &'static str,
    pub contact_me: &'static str,
    pub contact_page: &'static str,
    pub close_contact: &'static str,
    pub hello: &'static str,
    pub enquiry: &'static str,
    pub photo: &'static str,
    pub thanks: &'static str,
    pub back: &'static str,
    pub rights: &'static str,
    pub empty: &'static str,
    pub placeholder: &'static str,
    pub view: &'static str,
    pub view_photo: &'static str,
    pub panorama: &'static str,
    pub favourites: &'static str,
    pub close_favourites: &'static str,
    pub clear: &'static str,
    pub ask: &'static str,
    pub visitor: &'static str,
    pub email: &'static str,
    pub message: &'static str,
    pub send: &'static str,
    pub without_photo: &'static str,
    pub with_photos: &'static str,
}

pub(crate) static LANGUAGES: [Language; 5] = [
    Language {
        code: "en",
        name: "English",
        switch_label: "Language",
        skip: "Skip to content",
        home: "Home",
        galleries: "Galleries",
        gallery: "gallery",
        open_nav: "Open navigation",
        close_nav: "Close navigation",
        sitemap: "Site map",
        about: "About",
        close_about: "Close About",
        portrait: "Portrait of the photographer",
        contact: "Contact",
        contact_me: "Contact me",
        contact_page: "Contact page",
        close_contact: "Close contact form",
        hello: "Say hello",
        enquiry: "Photo enquiry",
        photo: "Photo",
        thanks: "Thank you",
        back: "Back to the photographs",
        rights: "All photographs, all rights reserved",
        empty: "No photos yet",
        placeholder: "Placeholder",
        view: "View",
        view_photo: "View photo",
        panorama: "View full panorama",
        favourites: "Favourites",
        close_favourites: "Close favourites",
        clear: "Clear all",
        ask: "Enquire about favourites",
        visitor: "Name",
        email: "Email",
        message: "Message",
        send: "Send",
        without_photo: "Send without photo",
        with_photos: "Send with listed photos",
    },
    Language {
        code: "fr",
        name: "Français",
        switch_label: "Langue",
        skip: "Aller au contenu",
        home: "Accueil",
        galleries: "Galeries",
        gallery: "Galerie",
        open_nav: "Ouvrir le menu",
        close_nav: "Fermer le menu",
        sitemap: "Plan du site",
        about: "À propos",
        close_about: "Fermer la présentation",
        portrait: "Portrait de l’artiste",
        contact: "Contact",
        contact_me: "Me contacter",
        contact_page: "Page de contact",
        close_contact: "Fermer le formulaire de contact",
        hello: "Écrivez-moi",
        enquiry: "Demande sur une photo",
        photo: "Photo",
        thanks: "Merci",
        back: "Retour aux photos",
        rights: "Tous droits réservés sur les photographies",
        empty: "Pas encore de photos",
        placeholder: "Exemple",
        view: "Voir",
        view_photo: "Voir la photo",
        panorama: "Voir le panorama complet",
        favourites: "Favoris",
        close_favourites: "Fermer les favoris",
        clear: "Tout effacer",
        ask: "Demande sur les favoris",
        visitor: "Nom",
        email: "Adresse e-mail",
        message: "Message",
        send: "Envoyer",
        without_photo: "Envoyer sans photo",
        with_photos: "Envoyer avec les photos indiquées",
    },
    Language {
        code: "es",
        name: "Español",
        switch_label: "Idioma",
        skip: "Saltar al contenido",
        home: "Inicio",
        galleries: "Galerías",
        gallery: "Galería",
        open_nav: "Abrir el menú",
        close_nav: "Cerrar el menú",
        sitemap: "Mapa del sitio",
        about: "Acerca de",
        close_about: "Cerrar la presentación",
        portrait: "Retrato del artista",
        contact: "Contacto",
        contact_me: "Contactar conmigo",
        contact_page: "Página de contacto",
        close_contact: "Cerrar el formulario de contacto",
        hello: "Escríbeme",
        enquiry: "Consulta sobre una foto",
        photo: "Foto",
        thanks: "Gracias",
        back: "Volver a las fotos",
        rights: "Todos los derechos reservados sobre las fotografías",
        empty: "Aún no hay fotos",
        placeholder: "Ejemplo",
        view: "Ver",
        view_photo: "Ver foto",
        panorama: "Ver la panorámica completa",
        favourites: "Favoritos",
        close_favourites: "Cerrar favoritos",
        clear: "Borrar todo",
        ask: "Consultar sobre favoritos",
        visitor: "Nombre",
        email: "Correo electrónico",
        message: "Mensaje",
        send: "Enviar",
        without_photo: "Enviar sin foto",
        with_photos: "Enviar con las fotos indicadas",
    },
    Language {
        code: "de",
        name: "Deutsch",
        switch_label: "Sprache",
        skip: "Zum Inhalt springen",
        home: "Startseite",
        galleries: "Galerien",
        gallery: "Galerie",
        open_nav: "Menü öffnen",
        close_nav: "Menü schließen",
        sitemap: "Sitemap",
        about: "Über mich",
        close_about: "Über mich schließen",
        portrait: "Porträt der fotografierenden Person",
        contact: "Kontakt",
        contact_me: "Kontakt aufnehmen",
        contact_page: "Kontaktseite",
        close_contact: "Kontaktformular schließen",
        hello: "Schreib mir",
        enquiry: "Fotoanfrage",
        photo: "Foto",
        thanks: "Vielen Dank",
        back: "Zurück zu den Fotos",
        rights: "Alle Rechte an den Fotos vorbehalten",
        empty: "Noch keine Fotos",
        placeholder: "Platzhalter",
        view: "Ansehen",
        view_photo: "Foto ansehen",
        panorama: "Ganzes Panorama ansehen",
        favourites: "Favoriten",
        close_favourites: "Favoriten schließen",
        clear: "Alle entfernen",
        ask: "Anfrage zu Favoriten",
        visitor: "Name",
        email: "E-Mail",
        message: "Nachricht",
        send: "Senden",
        without_photo: "Ohne Foto senden",
        with_photos: "Mit den aufgeführten Fotos senden",
    },
    Language {
        code: "it",
        name: "Italiano",
        switch_label: "Lingua",
        skip: "Vai al contenuto",
        home: "Home",
        galleries: "Gallerie",
        gallery: "Galleria",
        open_nav: "Apri il menu",
        close_nav: "Chiudi il menu",
        sitemap: "Mappa del sito",
        about: "Chi sono",
        close_about: "Chiudi la presentazione",
        portrait: "Ritratto dell’artista",
        contact: "Contatti",
        contact_me: "Contattami",
        contact_page: "Pagina dei contatti",
        close_contact: "Chiudi il modulo di contatto",
        hello: "Scrivimi",
        enquiry: "Richiesta su una foto",
        photo: "Foto",
        thanks: "Grazie",
        back: "Torna alle foto",
        rights: "Tutti i diritti sulle fotografie sono riservati",
        empty: "Ancora nessuna foto",
        placeholder: "Esempio",
        view: "Vedi",
        view_photo: "Vedi foto",
        panorama: "Vedi panorama completo",
        favourites: "Preferiti",
        close_favourites: "Chiudi i preferiti",
        clear: "Rimuovi tutto",
        ask: "Richiesta sui preferiti",
        visitor: "Nome",
        email: "Email",
        message: "Messaggio",
        send: "Invia",
        without_photo: "Invia senza foto",
        with_photos: "Invia con le foto elencate",
    },
];

pub(crate) const ENGLISH: &Language = &LANGUAGES[0];

impl Language {
    /// Only editorial fields pass through this lookup. Identity, layout and
    /// image URLs always come from the original published model.
    pub fn text<'a>(&self, data: &'a Value, key: &str) -> &'a str {
        data["localized"][self.code][key]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| data[key].as_str())
            .unwrap_or_default()
    }

    /// Each matched photo has already run the same alt and caption fallbacks
    /// as the base photo. Other fields such as EXIF stay on the base photo.
    pub fn photo_text<'a>(&self, data: &'a Value) -> &'a Value {
        data["localized"].get(self.code).unwrap_or(data)
    }

    pub fn photo_position(&self, number: usize, count: usize, title: &str) -> String {
        let (of, in_gallery) = match self.code {
            "fr" => ("sur", "dans"),
            "es" => ("de", "en"),
            "de" => ("von", "in"),
            "it" => ("di", "in"),
            _ => ("of", "in"),
        };
        let label = format!("{} {number} {of} {count}", self.photo);
        if title.is_empty() {
            label
        } else {
            format!("{label} {in_gallery} {title}")
        }
    }

    pub fn available(model: &Value) -> &'static [Self] {
        if model["multilingual"] == true {
            &LANGUAGES
        } else {
            &LANGUAGES[..1]
        }
    }

    pub fn select(model: &Value, query: Option<&str>) -> &'static Self {
        let Some(query) = query.filter(|_| model["multilingual"] == true) else {
            return ENGLISH;
        };
        let mut codes = url::form_urlencoded::parse(query.as_bytes())
            .filter_map(|(key, value)| (key == "lang").then_some(value));
        match (codes.next(), codes.next()) {
            (Some(code), None) => LANGUAGES.iter().find(|l| l.code == code).unwrap_or(ENGLISH),
            _ => ENGLISH,
        }
    }

    // Only called on site-generated paths. Keep the fragment last and the
    // original English spelling, including the optional enquiry key.
    pub fn url(&self, path: &str) -> String {
        let mut url = format!("/{}", path.trim_start_matches('/'));
        if self.code != ENGLISH.code {
            let end = url.find('#').unwrap_or(url.len());
            let separator = if url[..end].contains('?') { '&' } else { '?' };
            url.insert_str(end, &format!("{separator}lang={}", self.code));
        }
        url
    }

    pub fn fallback(&self) -> Option<&'static str> {
        (self.code != ENGLISH.code).then_some(ENGLISH.code)
    }
}

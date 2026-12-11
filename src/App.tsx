import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { LANG_STORAGE_KEY } from "./i18n";
import Projects from "./components/Projects";
import Clis from "./components/Clis";

function App() {
  const { t, i18n } = useTranslation();
  const [version, setVersion] = useState<string>("");

  useEffect(() => {
    invoke<string>("app_version")
      .then(setVersion)
      .catch(() => setVersion("?"));
  }, []);

  const changeLanguage = (lng: "fr" | "en") => {
    void i18n.changeLanguage(lng);
    localStorage.setItem(LANG_STORAGE_KEY, lng);
  };

  return (
    <main>
      <h1>{t("app.name")}</h1>
      <p>v{version}</p>
      <div role="group" aria-label={t("language.label")}>
        <button type="button" onClick={() => changeLanguage("fr")} aria-pressed={i18n.language === "fr"}>
          {t("language.fr")}
        </button>
        <button type="button" onClick={() => changeLanguage("en")} aria-pressed={i18n.language === "en"}>
          {t("language.en")}
        </button>
      </div>
      <Projects />
      <Clis />
    </main>
  );
}

export default App;

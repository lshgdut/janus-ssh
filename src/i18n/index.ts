import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import en from "./locales/en.json";
import zh from "./locales/zh.json";
import { readLanguage } from "@/lib/language";

i18n
  .use(initReactI18next)
  .init({
    resources: {
      en: { translation: en },
      zh: { translation: zh },
    },
    // The language the user picked last time — it has to be read before
    // the first render, or the app flashes English on every launch.
    lng: readLanguage() ?? "en",
    fallbackLng: "en",
    interpolation: { escapeValue: false },
  });

export { i18n };

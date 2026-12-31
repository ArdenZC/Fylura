import { createContext } from "react";
import { makeTranslator } from "../../../../i18n";

export const GraphicText = createContext(makeTranslator("en"));

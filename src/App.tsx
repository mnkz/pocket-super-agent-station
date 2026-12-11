import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

function App() {
  const [version, setVersion] = useState<string>("");

  useEffect(() => {
    invoke<string>("app_version")
      .then(setVersion)
      .catch(() => setVersion("?"));
  }, []);

  return (
    <main>
      <h1>Pocket Super Agent Station</h1>
      <p>v{version}</p>
    </main>
  );
}

export default App;

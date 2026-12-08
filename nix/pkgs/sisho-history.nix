{
  craneLib,
  git,
  jujutsu,
}:
let
  src = ../..;

  commonArgs = {
    inherit src;

    pname = "sisho-history";
    version = "0.1.1";

    nativeCheckInputs = [
      git
      jujutsu
    ];
  };

  cargoArtifacts = craneLib.buildDepsOnly commonArgs;
in
craneLib.buildPackage (
  commonArgs
  // {
    inherit cargoArtifacts;

    cargoExtraArgs = "-p sisho-history";

    doCheck = true;
  }
)

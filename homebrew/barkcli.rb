class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.81"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.81/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "3aedd37389764369231e655e719ab79d83a903517d1451c26d47b627a107163b"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.81/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "c3d4892e884adfbb1c64b4b24e8fe6a16da34bde772b73c1d7ddfd92997dd8ce"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.81/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "1cf295e8cdb0e0f040ab64db5aee1db6e0c03b18661666b09fb10612e14546f1"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.81/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "ee998f7cb110ec338b8d556235557dd75b11270e456ef04519351dcb39df2ec1"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end

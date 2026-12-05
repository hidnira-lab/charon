package tlscert

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"encoding/hex"
	"encoding/pem"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"testing"
	"time"
)

func readCert(t *testing.T, dir string) *x509.Certificate {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join(dir, CertFile))
	if err != nil {
		t.Fatal(err)
	}
	block, _ := pem.Decode(raw)
	if block == nil || block.Type != "CERTIFICATE" {
		t.Fatalf("%s is not a PEM certificate", CertFile)
	}
	c, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		t.Fatal(err)
	}
	return c
}

func TestEnsureMakesACertificateForAnAddress(t *testing.T) {
	dir := t.TempDir()
	now := time.Date(2026, 12, 5, 12, 0, 0, 0, time.UTC)
	created, err := Ensure(dir, "192.0.2.10", now)
	if err != nil || !created {
		t.Fatalf("Ensure = %v, %v; want created", created, err)
	}
	c := readCert(t, dir)
	if pk, ok := c.PublicKey.(*ecdsa.PublicKey); !ok || pk.Curve != elliptic.P256() {
		t.Errorf("public key is %T, want ECDSA P-256", c.PublicKey)
	}
	if len(c.IPAddresses) != 1 || c.IPAddresses[0].String() != "192.0.2.10" || len(c.DNSNames) != 0 {
		t.Errorf("SAN ips=%v dns=%v, want just 192.0.2.10", c.IPAddresses, c.DNSNames)
	}
	if c.IsCA {
		t.Error("the certificate must not be a CA")
	}
	if len(c.ExtKeyUsage) != 1 || c.ExtKeyUsage[0] != x509.ExtKeyUsageServerAuth {
		t.Errorf("ExtKeyUsage = %v, want server auth only", c.ExtKeyUsage)
	}
	if !c.NotBefore.Before(now) {
		t.Errorf("NotBefore %v is not before now, a clock a little behind would refuse it", c.NotBefore)
	}
	if got := c.NotAfter.Sub(now); got < 9*365*24*time.Hour || got > 11*365*24*time.Hour {
		t.Errorf("valid for %v, want about 10 years", got)
	}
	if runtime.GOOS != "windows" {
		st, err := os.Stat(filepath.Join(dir, KeyFile))
		if err != nil {
			t.Fatal(err)
		}
		if st.Mode().Perm() != 0o600 {
			t.Errorf("the private key has mode %v, want 0600", st.Mode().Perm())
		}
	}
}

func TestEnsureAcceptsAName(t *testing.T) {
	dir := t.TempDir()
	if _, err := Ensure(dir, "sync.example.com", time.Now()); err != nil {
		t.Fatal(err)
	}
	c := readCert(t, dir)
	if len(c.DNSNames) != 1 || c.DNSNames[0] != "sync.example.com" || len(c.IPAddresses) != 0 {
		t.Errorf("SAN ips=%v dns=%v, want just sync.example.com", c.IPAddresses, c.DNSNames)
	}
}

// A certificate that is made again would change the fingerprint, and every paired device
// would have to be paired again. So an existing pair of files is never replaced.
func TestEnsureKeepsWhatIsThere(t *testing.T) {
	dir := t.TempDir()
	if _, err := Ensure(dir, "192.0.2.10", time.Now()); err != nil {
		t.Fatal(err)
	}
	before, err := Fingerprint(filepath.Join(dir, CertFile))
	if err != nil {
		t.Fatal(err)
	}
	created, err := Ensure(dir, "192.0.2.99", time.Now())
	if err != nil || created {
		t.Fatalf("second Ensure = %v, %v; want not created", created, err)
	}
	after, _ := Fingerprint(filepath.Join(dir, CertFile))
	if before != after {
		t.Error("the fingerprint changed on the second Ensure")
	}
}

func TestEnsureRepairsAHalfPair(t *testing.T) {
	dir := t.TempDir()
	if _, err := Ensure(dir, "192.0.2.10", time.Now()); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(filepath.Join(dir, KeyFile)); err != nil {
		t.Fatal(err)
	}
	created, err := Ensure(dir, "192.0.2.10", time.Now())
	if err != nil || !created {
		t.Fatalf("Ensure with the key missing = %v, %v; want created", created, err)
	}
	if _, err := tls.LoadX509KeyPair(filepath.Join(dir, CertFile), filepath.Join(dir, KeyFile)); err != nil {
		t.Errorf("the pair does not load: %v", err)
	}
}

func TestFingerprintIsTheSHA256OfTheDER(t *testing.T) {
	dir := t.TempDir()
	if _, err := Ensure(dir, "192.0.2.10", time.Now()); err != nil {
		t.Fatal(err)
	}
	got, err := Fingerprint(filepath.Join(dir, CertFile))
	if err != nil {
		t.Fatal(err)
	}
	sum := sha256.Sum256(readCert(t, dir).Raw)
	if want := hex.EncodeToString(sum[:]); got != want {
		t.Errorf("Fingerprint = %s, want %s", got, want)
	}
	if len(got) != 64 {
		t.Errorf("fingerprint has %d characters, want 64 lowercase hex", len(got))
	}
}

func TestFingerprintOfSomethingElseIsAnError(t *testing.T) {
	p := filepath.Join(t.TempDir(), "x.pem")
	_ = os.WriteFile(p, []byte("not a certificate"), 0o600)
	if _, err := Fingerprint(p); err == nil {
		t.Error("want an error for a file that is not a PEM certificate")
	}
	if _, err := Fingerprint(filepath.Join(t.TempDir(), "missing.pem")); err == nil {
		t.Error("want an error for a missing file")
	}
}

// The made files work as the cert and key of a TLS 1.3 server, and a client that pins the
// fingerprint (and trusts no CA) talks to it, while one that pins another does not.
func TestAPinnedClientTalksToAServerThatUsesTheFiles(t *testing.T) {
	dir := t.TempDir()
	if _, err := Ensure(dir, "127.0.0.1", time.Now()); err != nil {
		t.Fatal(err)
	}
	pair, err := tls.LoadX509KeyPair(filepath.Join(dir, CertFile), filepath.Join(dir, KeyFile))
	if err != nil {
		t.Fatal(err)
	}
	srv := httptest.NewUnstartedServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { _, _ = w.Write([]byte("ok")) }))
	srv.TLS = &tls.Config{Certificates: []tls.Certificate{pair}, MinVersion: tls.VersionTLS13}
	srv.StartTLS()
	defer srv.Close()

	pin, _ := Fingerprint(filepath.Join(dir, CertFile))
	client := func(want string) *http.Client {
		return &http.Client{Transport: &http.Transport{TLSClientConfig: &tls.Config{
			InsecureSkipVerify: true, // the pin below is the check
			VerifyPeerCertificate: func(raw [][]byte, _ [][]*x509.Certificate) error {
				sum := sha256.Sum256(raw[0])
				if hex.EncodeToString(sum[:]) != want {
					return os.ErrPermission
				}
				return nil
			},
		}}}
	}
	if resp, err := client(pin).Get(srv.URL); err != nil {
		t.Errorf("the pinned client failed: %v", err)
	} else {
		resp.Body.Close()
	}
	if _, err := client("00" + pin[2:]).Get(srv.URL); err == nil {
		t.Error("a client pinning another fingerprint must be refused")
	}
}

func TestSplitHostGivesTheNameAndTheAddressDevicesUse(t *testing.T) {
	for _, c := range []struct{ in, host, hostPort string }{
		{"192.0.2.10", "192.0.2.10", "192.0.2.10:8443"},
		{"192.0.2.10:9000", "192.0.2.10", "192.0.2.10:9000"},
		{"sync.example.com", "sync.example.com", "sync.example.com:8443"},
		{"sync.example.com:8443", "sync.example.com", "sync.example.com:8443"},
		{"2001:db8::1", "2001:db8::1", "[2001:db8::1]:8443"},
		{"[2001:db8::1]:9000", "2001:db8::1", "[2001:db8::1]:9000"},
	} {
		host, hostPort := SplitHost(c.in)
		if host != c.host || hostPort != c.hostPort {
			t.Errorf("SplitHost(%q) = %q, %q; want %q, %q", c.in, host, hostPort, c.host, c.hostPort)
		}
	}
}

// The link is what the operator copies to a device. Its parts are what the app reads: the
// address, the secret or code, and the fingerprint to pin.
func TestLinkCarriesTheAddressTheSecretAndThePin(t *testing.T) {
	fp := "abcd"
	got := Link("192.0.2.10:8443", "charon-boot-xyz", fp)
	want := "charon://pair?fp=abcd&h=192.0.2.10%3A8443&t=charon-boot-xyz"
	if got != want {
		t.Errorf("Link = %s, want %s", got, want)
	}
}

<%@ Page Title="Login" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Login.aspx.cs" Inherits="ClassASPNET.LoginPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-right-to-bracket"></i> Sign in</h2>
        <p>Use <code>admin</code> or <code>viewer</code> with the password <code>sample-pass</code>.</p>
        <asp:Login ID="ctlLogin" runat="server" TitleText="" UserNameLabelText="User name" PasswordLabelText="Password" FailureText="The user name or password is wrong." DestinationPageUrl="~/Account/Status.aspx" OnLoggingIn="ctlLogin_LoggingIn" OnLoggedIn="ctlLogin_LoggedIn" OnLoginError="ctlLogin_LoginError" CreateUserText="Register" CreateUserUrl="~/Account/Register.aspx">
            <TextBoxStyle Width="14em" />
        </asp:Login>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-pen-ruler"></i> Templated login</h2>
        <asp:Login ID="ctlTemplated" runat="server" DestinationPageUrl="~/Default.aspx" RenderOuterTable="false">
            <LayoutTemplate>
                <div class="field"><asp:Label ID="lblUser" runat="server" AssociatedControlID="UserName" Text="User" /><asp:TextBox ID="UserName" runat="server" /></div>
                <div class="field"><asp:Label ID="lblPass" runat="server" AssociatedControlID="Password" Text="Password" /><asp:TextBox ID="Password" runat="server" TextMode="Password" /></div>
                <asp:Button ID="LoginButton" runat="server" CommandName="Login" Text="Enter" />
                <p class="error"><asp:Literal ID="FailureText" runat="server" EnableViewState="false" /></p>
            </LayoutTemplate>
        </asp:Login>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-key"></i> Password recovery</h2>
        <asp:PasswordRecovery ID="ctlRecovery" runat="server" OnVerifyingUser="ctlRecovery_VerifyingUser" OnSendingMail="ctlRecovery_SendingMail" MailDefinition-From="noreply@example.com" />
    </div>
</div>
</asp:Content>
